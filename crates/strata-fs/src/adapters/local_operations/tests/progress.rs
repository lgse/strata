// SPDX-License-Identifier: MIT

use std::sync::atomic::{AtomicBool, Ordering};

use super::fs_quirks::{Op, Racer};
use super::*;
use crate::test_support::PrivateContext;

fn item(p: &Path) -> PasteItem {
    PasteItem {
        source: Location::local(p),
        conflict: TransferConflict::FailIfExists,
        target_name: None,
    }
}

fn wait_flag(flag: &AtomicBool) {
    let t0 = Instant::now();
    while !flag.load(Ordering::Acquire) && t0.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn async_helpers_progress_tracker_and_fat32_checks() -> Result<(), Box<dyn Error>> {
    let cancel = gio::Cancellable::new();
    let c2 = cancel.clone();
    let file = gio::File::for_path("/f");
    let f = await_cancellable(&file, &cancel, move |_, _, r| {
        r.resolve(Ok::<_, glib::Error>(()));
        c2.cancel();
    });
    assert!(PrivateContext::new().block_on(f).is_ok());

    let _serial = serial()?;
    let ctx = glib::MainContext::default();
    let done = Rc::new(Cell::new(false));
    let d2 = done.clone();
    let t1 = ctx.spawn_local(async { Err::<(), _>(io_error("fail")) });
    let t2 = ctx.spawn_local(async move {
        glib::timeout_future(Duration::from_millis(10)).await;
        d2.set(true);
        Ok(())
    });
    let out = ctx.block_on(join_local_tasks(vec![("f", t1), ("d", t2)]));
    assert!(
        matches!(&out[0], ("f", Ok(Err(_)))) && matches!(&out[1], ("d", Ok(Ok(())))) && done.get()
    );

    // Progress tracker aggregates bytes across files and worker threads.
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let tr = TransferProgressTracker::new(
        OperationRequestId(24),
        Some(150),
        Some(2),
        Rc::new(move |e| em.borrow_mut().push(e)),
    );
    tr.emit();
    tr.begin_file("a.iso".into(), false).finish(Some(100));
    tr.finish_item(tr.reported(), Some(100), Some(1), None);
    let f2 = tr.begin_file("b.iso".into(), true);
    let rep = f2.reporter().expect("ok");
    thread::spawn(move || rep.record(20, 50))
        .join()
        .expect("ok");
    ctx.block_on(glib::timeout_future(
        TRANSFER_PROGRESS_INTERVAL + Duration::from_millis(10),
    ));
    assert!(ev.borrow().iter().any(|e| matches!(
        e,
        OperationEvent::TransferProgress {
            completed_items: 1,
            transferred_bytes: 120,
            ..
        }
    )));
    f2.finish(Some(50));
    assert!(matches!(
        ev.borrow().last(),
        Some(OperationEvent::TransferProgress {
            completed_files: 2,
            transferred_bytes: 150,
            ..
        })
    ));

    // FAT32 EFBIG skip_flush and >4 GiB transfer_sizes rejection.
    let err = glib::Error::new(gio::IOErrorEnum::Failed, "Error splicing file: EFBIG");
    let ((m1, s1), (m2, s2)) = (
        copy_failure_on_fat32(&err, true),
        copy_failure_on_fat32(&err, false),
    );
    assert!(
        s1 && m1.expect("ok").contains("wait for safe eject")
            && !s2
            && !m2.expect("ok").contains("safe eject")
    );
    let root = tempfile::tempdir()?;
    fs::create_dir_all(root.path().join("s/d"))?;
    fs::File::create(root.path().join("s/d/big.iso"))?.set_len(FAT32_MAX_FILE_SIZE + 1)?;
    let sf = gio::File::for_path(root.path().join("s"));
    let e = ctx
        .block_on(transfer_sizes(
            std::slice::from_ref(&sf),
            &gio::Cancellable::new(),
            Some(FAT32_MAX_FILE_SIZE),
        ))
        .expect_err("err");
    assert!(e.to_string().contains("big.iso") && e.to_string().contains("exFAT"));
    let sz = ctx.block_on(transfer_sizes(&[sf], &gio::Cancellable::new(), None))?;
    assert_eq!(
        (sz.total, sz.total_files),
        (Some(FAT32_MAX_FILE_SIZE + 1), Some(1))
    );
    Ok(())
}

#[test]
fn bulk_stage_and_streaming_progress_with_links() -> Result<(), Box<dyn Error>> {
    use std::os::unix::fs::MetadataExt;
    let _serial = serial()?;
    // Bulk copy streams mid-file bytes and preserves hard links, nested folders, and symlinks.
    let root = tempfile::tempdir()?;
    let (src, dst) = (root.path().join("s"), root.path().join("d"));
    fs::create_dir_all(src.join("tree/sub"))?;
    fs::create_dir(&dst)?;
    fs::write(src.join("tree/a"), vec![7; 64 * 1024])?;
    fs::hard_link(src.join("tree/a"), src.join("tree/sub/b"))?;
    std::os::unix::fs::symlink("first target", src.join("tree/lnk"))?;
    let mut items: Vec<_> = (0..9)
        .map(|i| {
            let p = src.join(format!("f-{i}"));
            fs::write(&p, vec![7; if i == 0 { 2 * 1024 * 1024 } else { 0 }]).expect("ok");
            item(&p)
        })
        .collect();
    std::os::unix::fs::symlink("f-0", src.join("lnk"))?;
    items.extend([item(&src.join("tree")), item(&src.join("lnk"))]);
    let streamed = Arc::new(AtomicBool::new(false));
    let (w, sf) = (streamed.clone(), streamed.clone());
    let _sq = FsQuirks::install(&src, Quirks::default());
    let _dq = FsQuirks::install(
        &dst,
        Quirks {
            before: vec![(Op::Write, "*", 1, Box::new(move || wait_flag(&w)) as Racer)],
            ..Quirks::default()
        },
    );
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let req = PasteRequest {
        id: OperationRequestId(30),
        destination: Location::local(&dst),
        items,
        move_sources: false,
    };
    let _op = LocalOperationProvider.paste(
        req,
        Rc::new(move |e| {
            if matches!(
                e,
                OperationEvent::TransferProgress {
                    completed_items: 0,
                    transferred_bytes: 1..,
                    ..
                }
            ) {
                sf.store(true, Ordering::Release);
            }
            em.borrow_mut().push(e);
        }),
    );
    drive_until_transfer_settles(&ev);
    let ev = ev.take();
    assert!(
        matches!(ev.last(), Some(OperationEvent::Pasted { locations, .. }) if locations.len() == 11)
    );
    let (a, b) = (
        fs::metadata(dst.join("tree/a"))?,
        fs::metadata(dst.join("tree/sub/b"))?,
    );
    assert!(streamed.load(Ordering::Acquire) && a.ino() == b.ino() && a.nlink() == 2);
    assert!(
        fs::read_link(dst.join("lnk"))? == Path::new("f-0")
            && fs::read_link(dst.join("tree/lnk"))? == Path::new("first target")
    );
    Ok(())
}

// SPDX-License-Identifier: MIT

use std::sync::{
    Mutex,
    atomic::{AtomicUsize, Ordering},
    mpsc,
};

use super::fs_quirks::{Op, Racer, Silly, Trash};
use super::*;
use crate::services::{RenameRequest, file_activity};

struct Preview {
    stopped: Arc<AtomicUsize>,
    intact: Arc<Mutex<Option<bool>>>,
    close: mpsc::Sender<()>,
    reader: Option<thread::JoinHandle<()>>,
}

impl Preview {
    fn of(path: &Path) -> Self {
        use std::os::unix::fs::MetadataExt;
        let file = fs::File::open(path).expect("ok");
        let ino = file.metadata().expect("ok").ino();
        let (close, closed) = mpsc::channel();
        let (stopped, intact) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(None)));
        let (cs, tx) = (stopped.clone(), close.clone());
        let hold = file_activity::hold([path], move || {
            cs.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(());
        })
        .expect("ok");
        let (seen, ic, p) = (stopped.clone(), intact.clone(), path.to_path_buf());
        let reader = thread::spawn(move || {
            let _ = closed.recv_timeout(Duration::from_secs(10));
            if seen.load(Ordering::SeqCst) > 0 {
                *ic.lock().expect("ok") =
                    Some(fs::symlink_metadata(&p).is_ok_and(|m| m.ino() == ino));
            }
            drop((file, hold));
        });
        Self {
            stopped,
            intact,
            close,
            reader: Some(reader),
        }
    }
    fn join(&mut self) {
        let _ = self.close.send(());
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
    fn stopped_before_change(mut self) -> bool {
        self.join();
        *self.intact.lock().expect("ok") == Some(true)
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        self.join();
    }
}

fn settled(e: &OperationEvent) -> bool {
    matches!(
        e,
        OperationEvent::Renamed { .. }
            | OperationEvent::Pasted { .. }
            | OperationEvent::TransferFailed { .. }
            | OperationEvent::Deleted { .. }
            | OperationEvent::CompletedWithErrors { .. }
            | OperationEvent::Restored { .. }
            | OperationEvent::RestoreCompletedWithErrors { .. }
            | OperationEvent::Cancelled { .. }
            | OperationEvent::Failed { .. }
    )
}

fn run_op(start: impl FnOnce(Rc<dyn Fn(OperationEvent)>) -> LoadHandle) -> Vec<OperationEvent> {
    let ev = Rc::new(RefCell::new(Vec::new()));
    let em = ev.clone();
    let _op = start(Rc::new(move |e| em.borrow_mut().push(e)));
    wait_for_operation(&ev, settled);
    ev.take()
}

#[test]
fn preview_release_on_nfs_unresponsive_mount_merge_trash_and_symlink_rename()
-> Result<(), Box<dyn Error>> {
    let _serial = serial()?;

    // NFS delete releases preview before mutating folder.
    let root = tempfile::tempdir()?;
    let dir = root.path().join("folder");
    fs::create_dir(&dir)?;
    fs::write(dir.join("song.ogg"), b"held")?;
    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            silly_rename: Some(Silly::nfs()),
            ..Quirks::default()
        },
    );
    let pv = Preview::of(&dir.join("song.ogg"));
    let req = DeleteRequest {
        id: OperationRequestId(1),
        entries: vec![directory_entry(&dir)],
        permanent: true,
    };
    let ev = run_op(|emit| LocalOperationProvider.delete(req, emit));
    assert!(
        matches!(ev.last(), Some(OperationEvent::Deleted { .. }))
            && pv.stopped_before_change()
            && !dir.exists()
    );

    // Unresponsive mount fences lexically within RELEASE_BUDGET.
    let root = tempfile::tempdir()?;
    let dir = root.path().join("folder");
    fs::create_dir(&dir)?;
    fs::write(dir.join("a.txt"), b"a")?;
    let (unpark, parked) = mpsc::channel::<()>();
    let parked = Mutex::new(parked);
    let r: Racer = Box::new(move || {
        let _ = parked
            .lock()
            .expect("ok")
            .recv_timeout(Duration::from_secs(30));
    });
    let _s = FsQuirks::install(
        root.path(),
        Quirks {
            before: vec![(Op::OpenPath, "*", 0, r)],
            ..Quirks::default()
        },
    );
    let pv = Preview::of(&dir.join("a.txt"));
    let (ev, t0) = (Rc::new(RefCell::new(Vec::new())), Instant::now());
    let em = ev.clone();
    let req = DeleteRequest {
        id: OperationRequestId(2),
        entries: vec![directory_entry(&dir)],
        permanent: true,
    };
    let _op = LocalOperationProvider.delete(req, Rc::new(move |e| em.borrow_mut().push(e)));
    while pv.stopped.load(Ordering::SeqCst) == 0 {
        assert!(t0.elapsed() < Duration::from_secs(10));
        glib::MainContext::default().iteration(false);
        thread::sleep(Duration::from_millis(1));
    }
    let refused = file_activity::hold([dir.join("b.txt")], || {}).is_err();
    wait_for_operation(&ev, settled);
    let _ = unpark.send(());
    assert!(
        refused
            && !dir.exists()
            && t0.elapsed() < super::super::release::RELEASE_BUDGET + Duration::from_secs(3)
    );

    // Merge fences replaced originals, leaves siblings previewable, and activates targets.
    let root = tempfile::tempdir()?;
    let (src, dst) = (root.path().join("s"), root.path().join("d"));
    for (b, f, v) in [
        (&src, "r/a", "na"),
        (&dst, "r/a", "oa"),
        (&dst, "r/b", "ob"),
    ] {
        fs::create_dir_all(b.join(f).parent().expect("ok"))?;
        fs::write(b.join(f), v)?;
    }
    let into = Location::uri(gio::File::for_path(&dst).uri());
    let (orig_pv, sib_pv) = (Preview::of(&dst.join("r/a")), Preview::of(&dst.join("r/b")));
    let seen = Arc::new(Mutex::new([false; 3]));
    let (s1, st, tgt, loc) = (
        seen.clone(),
        orig_pv.stopped.clone(),
        dst.join("r"),
        into.clone(),
    );
    let _sq = FsQuirks::install(&src, Quirks::default());
    let _dq = FsQuirks::install(
        &dst,
        Quirks {
            trash: Trash::Unsupported,
            before: vec![(
                Op::Rename,
                "a",
                0,
                Box::new(move || {
                    *s1.lock().expect("ok") = [
                        st.load(Ordering::SeqCst) > 0,
                        file_activity::is_active_in(&tgt),
                        file_activity::is_active_at(&loc),
                    ];
                }),
            )],
            ..Quirks::default()
        },
    );
    let item = PasteItem {
        source: Location::local(src.join("r")),
        conflict: TransferConflict::Merge,
        target_name: None,
    };
    run_paste(PasteRequest {
        id: OperationRequestId(3),
        destination: into,
        items: vec![item],
        move_sources: false,
    });
    assert!(
        *seen.lock().expect("ok") == [true; 3]
            && sib_pv.stopped.load(Ordering::SeqCst) == 0
            && fs::read(dst.join("r/a"))? == b"na"
    );

    // GVfs volume trash entry release stops preview and activates target folder.
    let root = tempfile::tempdir()?;
    let orig = root.path().join("music/song.ogg");
    let (trashed, _) =
        volume_trash_entry(root.path(), "song.ogg", &orig.to_string_lossy(), b"held")?;
    let info = gio::FileInfo::new();
    info.set_display_name("song.ogg");
    info.set_attribute_string(
        gio::FILE_ATTRIBUTE_STANDARD_TARGET_URI,
        &gio::File::for_path(&trashed).uri(),
    );
    let listed = Location::uri(format!(
        "trash:///{}",
        trashed.to_string_lossy().replace('/', "%5C")
    ));
    let entry = super::super::restore::gvfs_trash_entry(listed, &info, &orig);
    let pv = Preview::of(&trashed);
    let _op = glib::MainContext::default().block_on(super::super::restore::release_trashed(
        &[entry],
        &gio::Cancellable::new(),
    ));
    assert!(
        pv.stopped.load(Ordering::SeqCst) > 0
            && file_activity::is_active_in(&root.path().join("music"))
    );

    // Symlink-aliased rename releases canonicalized preview before mutating target.
    let dir = tempfile::tempdir()?;
    let r = dir.path();
    fs::write(r.join("a.txt"), b"a")?;
    std::os::unix::fs::symlink(r, r.join("link"))?;
    let pv = Preview::of(&r.join("a.txt").canonicalize()?);
    run_op(|emit| {
        LocalOperationProvider.rename(
            RenameRequest {
                id: OperationRequestId(4),
                entry: file_entry(&r.join("link/a.txt")),
                new_name: "b.txt".into(),
            },
            emit,
        )
    });
    assert!(pv.stopped_before_change());
    Ok(())
}

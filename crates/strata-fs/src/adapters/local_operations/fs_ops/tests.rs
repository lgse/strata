// SPDX-License-Identifier: MIT

use std::{
    collections::BTreeSet,
    ffi::{OsStr, OsString},
    ops::ControlFlow,
    os::fd::AsFd,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::mpsc,
    thread,
    time::Duration,
};

use rustix::fs::{AtFlags, FileType, Mode, OFlags, StatxFlags};

use super::{Entry, FsOps, OffMain, System};
use crate::util::ui_thread::{self, Exception};

#[test]
fn off_main_drop_and_ui_thread_seam_guard() {
    struct ReportsDrop(mpsc::Sender<thread::ThreadId>);
    impl Drop for ReportsDrop {
        fn drop(&mut self) {
            let _ = self.0.send(thread::current().id());
        }
    }
    thread::spawn(|| {
        ui_thread::mark();
        let (tx, rx) = mpsc::channel();
        drop(OffMain::new(ReportsDrop(tx)));
        assert_ne!(
            rx.recv_timeout(Duration::from_secs(10)).expect("dropped"),
            thread::current().id()
        );

        #[cfg(debug_assertions)]
        {
            let folder = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
            let root = {
                let _setup = ui_thread::allow(Exception::TestSetup);
                System
                    .open_path(OsStr::new("/"), folder, Mode::empty())
                    .expect("root")
            };
            let refused =
                |f: fn(&rustix::fd::OwnedFd)| catch_unwind(AssertUnwindSafe(|| f(&root))).is_err();
            assert!(refused(|_| drop(System.open_path(
                OsStr::new("/"),
                OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty()
            ))));
            assert!(refused(|r| drop(System.open_at(
                Entry::new(r, OsStr::new(".")),
                OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                Mode::empty(),
                None
            ))));
            assert!(refused(|r| drop(System.stat_vfs(r.as_fd()))));
        }
    })
    .join()
    .expect("marked thread");
}

#[test]
fn folder_stamp_and_chunked_getdents_listing() {
    let root = tempfile::tempdir().expect("fixture");
    let real = root.path().join("real");
    std::fs::create_dir(&real).expect("dir");
    std::os::unix::fs::symlink(&real, root.path().join("link")).expect("link");
    let mount_id = rustix::fs::statx(rustix::fs::CWD, &real, AtFlags::empty(), StatxFlags::MNT_ID)
        .expect("mnt")
        .stx_mnt_id;
    let stamp = |p: &std::path::Path, sync| {
        let s = System.folder_stamp(p, sync).expect("stamp");
        (
            s.kind, s.device, s.inode, s.birth, s.modified, s.changed, s.mount_id,
        )
    };
    let through_link = stamp(&root.path().join("link"), false);
    assert_eq!(through_link, stamp(&real, false));
    assert_eq!(through_link, stamp(&real, true));
    assert_eq!(
        (through_link.0, through_link.6),
        (FileType::Directory, Some(mount_id))
    );

    let list_dir = tempfile::tempdir().expect("list");
    let names: BTreeSet<OsString> = (0..300)
        .map(|i| OsString::from(format!("{i:03}-{}", "x".repeat(196))))
        .collect();
    for n in &names {
        crate::test_support::create_empty_file(&list_dir.path().join(n)).expect("file");
    }
    std::fs::create_dir(list_dir.path().join("folder")).expect("dir");
    let open = || {
        rustix::fs::open(
            list_dir.path(),
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .expect("open")
    };

    let (mut chunks, mut listed, mut folders) = (0, BTreeSet::new(), Vec::new());
    System
        .list_chunks(open().as_fd(), &mut |chunk| {
            chunks += 1;
            for (n, k) in chunk {
                if k == FileType::Directory {
                    folders.push(n);
                } else {
                    assert_eq!(k, FileType::RegularFile);
                    listed.insert(n);
                }
            }
            ControlFlow::Continue(())
        })
        .expect("list");
    assert!(chunks > 1 && listed == names && folders == [OsString::from("folder")]);

    let mut stopped = 0;
    System
        .list_chunks(open().as_fd(), &mut |_| {
            stopped += 1;
            ControlFlow::Break(())
        })
        .expect("break");
    assert_eq!(stopped, 1);
}

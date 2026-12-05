// SPDX-License-Identifier: MIT

use std::{
    fs,
    os::unix::fs::symlink,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc::Receiver,
    },
    time::{Duration, Instant},
};

use super::*;
use crate::{
    adapters::{MountTable, mount_lanes, mount_watch},
    model::{EntryKind, MetadataValue},
    services::{
        Responsiveness,
        search::{SearchCoverage, SearchLimits, index_filter, mount_lane},
    },
    test_support::{Gate, isolated_test},
};

const MODULE: &str = "services::search::tests::mount_lanes";

fn wait_done(rx: &Receiver<SearchEvent>, timeout: Duration) -> (Vec<SearchItem>, SearchCoverage) {
    let dl = Instant::now() + timeout;
    loop {
        let rem = dl.saturating_duration_since(Instant::now());
        assert!(!rem.is_zero(), "timed out");
        let SearchEvent::Results {
            items,
            indexing,
            coverage,
            ..
        } = rx.recv_timeout(rem).expect("ok");
        if !indexing {
            return (items, coverage);
        }
    }
}

fn publish_nas(nas: &Path) {
    mount_watch::publish_for_isolated_test(Some(MountTable::parse(format!(
        "1 0 8:1 / / rw - ext4 /dev/root rw\n42 1 0:90 / {} rw - nfs4 nas:/export rw\n",
        nas.display()
    ))));
}

fn stall_nas(nas: &Path) -> mount_lanes::Admitted {
    publish_nas(nas);
    let ticket = mount_lanes::admit(nas, mount_lanes::Class::Interactive).expect("ok");
    std::thread::sleep(mount_lanes::STALLED_AFTER + Duration::from_millis(150));
    assert_eq!(mount_lanes::responsiveness(nas), Responsiveness::Stalled);
    ticket
}

#[test]
fn stalled_nested_mount_roots_and_symlinks_preserve_local_siblings() {
    isolated_test(
        &format!("{MODULE}::stalled_nested_mount_roots_and_symlinks_preserve_local_siblings"),
        || {
            let root = tempfile::tempdir().expect("ok");
            let (local, nas) = (root.path().join("local"), root.path().join("nas"));
            fs::create_dir(&local).expect("ok");
            fs::create_dir(&nas).expect("ok");
            fs::write(local.join("keep.txt"), b"l").expect("ok");
            let target = nas.join("behind.txt");
            fs::write(&target, b"r").expect("ok");
            symlink(&target, local.join("nas-link.txt")).expect("ok");
            let _stuck = stall_nas(&nas);

            // Nested stalled mount skipped while local sibling & symlink indexed.
            let t0 = Instant::now();
            let (s, e) = index_tree(root.path().to_path_buf(), false);
            s.query("txt");
            let (it, cov) = wait_done(&e, Duration::from_secs(5));
            assert!(t0.elapsed() < Duration::from_secs(1) && cov.unreadable && !cov.time_limit);
            assert!(
                it.iter().any(|i| i.name == "keep.txt")
                    && !it.iter().any(|i| i.name == "behind.txt")
            );
            assert_eq!(
                mount_lanes::responsiveness(&local),
                Responsiveness::Answering
            );
            drop(s);

            // Stalled root in multi-root walk & flat directory filter.
            let (s2, e2) = index_trees(vec![nas.clone(), local.clone()], false);
            s2.query("txt");
            let (it, cov) = wait_done(&e2, Duration::from_secs(5));
            assert!(
                cov.unreadable
                    && it.iter().any(|i| i.name == "keep.txt")
                    && !it.iter().any(|i| i.name == "behind.txt")
            );
            drop(s2);

            let (f, fe) = index_filter(nas.clone(), false, false, SearchLimits::default());
            f.query("behind");
            let (it, cov) = wait_done(&fe, Duration::from_secs(5));
            assert!(cov.unreadable && it.is_empty());
            drop(f);

            // Symlink into stalled mount stays indexed without tripping parent lane.
            for rec in [true, false] {
                let (s, e) = if rec {
                    index_tree(local.clone(), false)
                } else {
                    index_filter(local.clone(), false, false, SearchLimits::default())
                };
                s.query("nas-link");
                let (it, cov) = wait_done(&e, Duration::from_secs(5));
                assert!(
                    !cov.is_partial()
                        && it.len() == 1
                        && it[0].kind == EntryKind::SymbolicLink
                        && it[0].mode == MetadataValue::Unknown
                );
                assert_eq!(
                    mount_lanes::responsiveness(&local),
                    Responsiveness::Answering
                );
            }
        },
    );
}

#[test]
fn live_stalling_remote_mount_marks_lane_stalled_finishes_local_and_recovers() {
    isolated_test(
        &format!(
            "{MODULE}::live_stalling_remote_mount_marks_lane_stalled_finishes_local_and_recovers"
        ),
        || {
            let root = tempfile::tempdir().expect("ok");
            let (local, nas) = (root.path().join("local"), root.path().join("nas"));
            fs::create_dir_all(&local).expect("ok");
            fs::create_dir_all(nas.join("sub-a")).expect("ok");
            fs::create_dir_all(nas.join("sub-b")).expect("ok");
            fs::write(local.join("local-note.txt"), b"l").expect("ok");
            fs::write(nas.join("sub-a/remote-note.txt"), b"r").expect("ok");
            publish_nas(&nas);

            let (gate, calls, done) = (
                Arc::new(Gate::default()),
                Arc::new(AtomicUsize::new(0)),
                Arc::new(AtomicBool::new(false)),
            );
            let (hn, hg, hc, hd) = (nas.clone(), gate.clone(), calls.clone(), done.clone());
            mount_lane::set_remote_open_hook_for_isolated_test(Some(Arc::new(move |p| {
                if p.starts_with(&hn) {
                    hc.fetch_add(1, Ordering::AcqRel);
                    (hg.racer())();
                    hd.store(true, Ordering::Release);
                }
            })));

            let (s1, e1) = index_tree(root.path().to_path_buf(), false);
            s1.query("note");
            let (it, cov) = wait_done(&e1, Duration::from_secs(8));
            assert!(
                cov.unreadable
                    && !cov.time_limit
                    && it.iter().any(|i| i.name == "local-note.txt")
                    && !it.iter().any(|i| i.name == "remote-note.txt")
            );
            assert_eq!(
                (
                    calls.load(Ordering::Acquire),
                    mount_lanes::responsiveness(&nas),
                    mount_lanes::responsiveness(&local)
                ),
                (1, Responsiveness::Stalled, Responsiveness::Answering)
            );
            drop(s1);

            let t0 = Instant::now();
            let (s2, e2) = index_tree(root.path().to_path_buf(), false);
            s2.query("note");
            let (it, cov) = wait_done(&e2, Duration::from_secs(5));
            assert!(
                t0.elapsed() < Duration::from_secs(1)
                    && cov.unreadable
                    && it.iter().any(|i| i.name == "local-note.txt")
                    && calls.load(Ordering::Acquire) == 1
            );
            drop(s2);

            mount_lane::set_remote_open_hook_for_isolated_test(None);
            gate.release();
            let dl = Instant::now() + Duration::from_secs(5);
            while !done.load(Ordering::Acquire) {
                assert!(Instant::now() < dl);
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(50));

            let (s3, e3) = index_tree(root.path().to_path_buf(), false);
            s3.query("note");
            let (it, cov) = wait_done(&e3, Duration::from_secs(5));
            assert!(
                !cov.is_partial()
                    && it.iter().any(|i| i.name == "local-note.txt")
                    && it.iter().any(|i| i.name == "remote-note.txt")
            );
            assert_eq!(mount_lanes::responsiveness(&nas), Responsiveness::Answering);
        },
    );
}

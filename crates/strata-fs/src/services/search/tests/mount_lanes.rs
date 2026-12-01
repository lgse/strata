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

fn wait_until_finished(
    receiver: &Receiver<SearchEvent>,
    timeout: Duration,
) -> (Vec<SearchItem>, SearchCoverage) {
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(!remaining.is_zero(), "timed out waiting for search walk");
        let SearchEvent::Results {
            items,
            indexing,
            coverage,
            ..
        } = receiver
            .recv_timeout(remaining)
            .expect("search event before timeout");
        if !indexing {
            return (items, coverage);
        }
    }
}

fn publish_nas_mount(nas_dir: &Path) {
    let table = MountTable::parse(format!(
        "1 0 8:1 / / rw - ext4 /dev/root rw\n\
         42 1 0:90 / {} rw - nfs4 nas:/export rw\n",
        nas_dir.display()
    ));
    mount_watch::publish_for_isolated_test(Some(table));
}

#[test]
fn already_stalled_nested_mount_is_skipped_without_stalling_parent() {
    isolated_test(
        &format!("{MODULE}::already_stalled_nested_mount_is_skipped_without_stalling_parent"),
        || {
            let root = tempfile::tempdir().expect("fixture");
            let local_dir = root.path().join("local");
            let nas_dir = root.path().join("nas");
            fs::create_dir(&local_dir).expect("local subdir");
            fs::create_dir(&nas_dir).expect("nas subdir");
            fs::write(local_dir.join("keep-report.txt"), b"local").expect("local file");
            fs::write(nas_dir.join("behind-stall.txt"), b"remote").expect("nas file");

            publish_nas_mount(&nas_dir);

            let _stuck = mount_lanes::admit(&nas_dir, mount_lanes::Class::Interactive)
                .expect("admit nested mount");
            std::thread::sleep(mount_lanes::STALLED_AFTER + Duration::from_millis(150));
            assert_eq!(
                mount_lanes::responsiveness(&nas_dir),
                Responsiveness::Stalled
            );

            let started = Instant::now();
            let (search, events) = index_tree(root.path().to_path_buf(), false);
            search.query("txt");
            let (items, coverage) = wait_until_finished(&events, Duration::from_secs(5));

            assert!(
                started.elapsed() < Duration::from_secs(1),
                "skipping an already stalled nested mount must not wait"
            );
            assert!(coverage.unreadable);
            assert!(!coverage.time_limit);
            assert!(
                items.iter().any(|item| item.name == "keep-report.txt"),
                "healthy local siblings must still be indexed: {items:?}"
            );
            assert!(
                !items.iter().any(|item| item.name == "behind-stall.txt"),
                "entries inside the stalled nested mount must be skipped: {items:?}"
            );
            assert_eq!(
                mount_lanes::responsiveness(&local_dir),
                Responsiveness::Answering,
                "skipping a stalled nested mount must not trip the parent mount's lane"
            );
            assert_eq!(
                mount_lanes::responsiveness(&nas_dir),
                Responsiveness::Stalled
            );
        },
    );
}

#[test]
fn stalled_root_is_skipped_for_recursive_and_directory_searches() {
    isolated_test(
        &format!("{MODULE}::stalled_root_is_skipped_for_recursive_and_directory_searches"),
        || {
            let root = tempfile::tempdir().expect("fixture");
            let local_root = root.path().join("local");
            let nas_root = root.path().join("nas");
            fs::create_dir(&local_root).expect("local root");
            fs::create_dir(&nas_root).expect("nas root");
            fs::write(local_root.join("alpha.txt"), b"local").expect("local file");
            fs::write(nas_root.join("beta.txt"), b"remote").expect("nas file");

            publish_nas_mount(&nas_root);

            let _stuck = mount_lanes::admit(&nas_root, mount_lanes::Class::Interactive)
                .expect("admit nas root");
            std::thread::sleep(mount_lanes::STALLED_AFTER + Duration::from_millis(150));

            let started = Instant::now();
            let (search, events) = index_trees(vec![nas_root.clone(), local_root.clone()], false);
            search.query("txt");
            let (items, coverage) = wait_until_finished(&events, Duration::from_secs(5));
            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(coverage.unreadable);
            assert!(items.iter().any(|item| item.name == "alpha.txt"));
            assert!(!items.iter().any(|item| item.name == "beta.txt"));
            drop(search);

            let started = Instant::now();
            let (filter, filter_events) =
                index_filter(nas_root.clone(), false, false, SearchLimits::default());
            filter.query("beta");
            let (items, coverage) = wait_until_finished(&filter_events, Duration::from_secs(5));
            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(coverage.unreadable);
            assert!(items.is_empty());
        },
    );
}

#[test]
fn symlink_into_stalled_mount_stays_indexed_without_tripping_parent_lane() {
    isolated_test(
        &format!("{MODULE}::symlink_into_stalled_mount_stays_indexed_without_tripping_parent_lane"),
        || {
            let root = tempfile::tempdir().expect("fixture");
            let local_dir = root.path().join("local");
            let nas_dir = root.path().join("nas");
            fs::create_dir(&local_dir).expect("local subdir");
            fs::create_dir(&nas_dir).expect("nas subdir");
            let target = nas_dir.join("secret.txt");
            fs::write(&target, b"remote").expect("nas file");
            symlink(&target, local_dir.join("nas-link.txt")).expect("symlink to nas");

            publish_nas_mount(&nas_dir);

            let _stuck = mount_lanes::admit(&nas_dir, mount_lanes::Class::Interactive)
                .expect("admit nas mount");
            std::thread::sleep(mount_lanes::STALLED_AFTER + Duration::from_millis(150));

            let (search, events) = index_tree(local_dir.clone(), false);
            search.query("nas-link");
            let (items, coverage) = wait_until_finished(&events, Duration::from_secs(5));
            assert!(!coverage.is_partial());
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].kind, EntryKind::SymbolicLink);
            assert_eq!(items[0].mode, MetadataValue::Unknown);
            assert_eq!(
                mount_lanes::responsiveness(&local_dir),
                Responsiveness::Answering
            );
            drop(search);

            let (filter, filter_events) =
                index_filter(local_dir.clone(), false, false, SearchLimits::default());
            filter.query("nas-link");
            let (items, coverage) = wait_until_finished(&filter_events, Duration::from_secs(5));
            assert!(!coverage.is_partial());
            assert_eq!(items.len(), 1);
            assert_eq!(items[0].kind, EntryKind::SymbolicLink);
            assert_eq!(items[0].mode, MetadataValue::Unknown);
        },
    );
}

#[test]
fn live_stalling_remote_mount_marks_lane_stalled_and_finishes_local_siblings() {
    isolated_test(
        &format!(
            "{MODULE}::live_stalling_remote_mount_marks_lane_stalled_and_finishes_local_siblings"
        ),
        || {
            let root = tempfile::tempdir().expect("fixture");
            let local_dir = root.path().join("local");
            let nas_dir = root.path().join("nas");
            let nas_sub_a = nas_dir.join("sub-a");
            let nas_sub_b = nas_dir.join("sub-b");
            fs::create_dir_all(&local_dir).expect("local subdir");
            fs::create_dir_all(&nas_sub_a).expect("nas sub-a");
            fs::create_dir_all(&nas_sub_b).expect("nas sub-b");
            fs::write(local_dir.join("local-note.txt"), b"local").expect("local file");
            fs::write(nas_sub_a.join("remote-note.txt"), b"remote").expect("remote file");

            publish_nas_mount(&nas_dir);

            let gate = Arc::new(Gate::default());
            let open_calls = Arc::new(AtomicUsize::new(0));
            let worker_finished = Arc::new(AtomicBool::new(false));
            let hook_nas = nas_dir.clone();
            let hook_gate = gate.clone();
            let hook_calls = open_calls.clone();
            let hook_finished = worker_finished.clone();
            mount_lane::set_remote_open_hook_for_isolated_test(Some(Arc::new(move |path| {
                if path.starts_with(&hook_nas) {
                    hook_calls.fetch_add(1, Ordering::AcqRel);
                    (hook_gate.racer())();
                    hook_finished.store(true, Ordering::Release);
                }
            })));

            let (first, first_events) = index_tree(root.path().to_path_buf(), false);
            first.query("note");
            let (items, coverage) = wait_until_finished(&first_events, Duration::from_secs(8));

            assert!(coverage.unreadable);
            assert!(
                !coverage.time_limit,
                "a remote mount stall must report unreadable, not the overall time budget"
            );
            assert!(items.iter().any(|item| item.name == "local-note.txt"));
            assert!(!items.iter().any(|item| item.name == "remote-note.txt"));
            assert_eq!(open_calls.load(Ordering::Acquire), 1);
            assert_eq!(
                mount_lanes::responsiveness(&nas_dir),
                Responsiveness::Stalled
            );
            assert_eq!(
                mount_lanes::responsiveness(&local_dir),
                Responsiveness::Answering,
                "a stalling remote nested mount must not stall the parent local mount"
            );
            drop(first);

            // Follow-up search while stalled must refuse immediately without piling up workers.
            let started = Instant::now();
            let (second, second_events) = index_tree(root.path().to_path_buf(), false);
            second.query("note");
            let (items, coverage) = wait_until_finished(&second_events, Duration::from_secs(5));
            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(coverage.unreadable);
            assert!(items.iter().any(|item| item.name == "local-note.txt"));
            assert_eq!(
                open_calls.load(Ordering::Acquire),
                1,
                "follow-up walks while stalled must not spawn extra reads on the dead mount"
            );
            drop(second);

            // Once the server answers again, the lane recovers and subsequent walks index it.
            mount_lane::set_remote_open_hook_for_isolated_test(None);
            gate.release();
            let deadline = Instant::now() + Duration::from_secs(5);
            while !worker_finished.load(Ordering::Acquire) {
                assert!(Instant::now() < deadline, "stalled worker failed to exit");
                std::thread::sleep(Duration::from_millis(10));
            }
            // Give the detached worker a moment to finish its slice and drop its ticket.
            std::thread::sleep(Duration::from_millis(50));

            let (recovered, recovered_events) = index_tree(root.path().to_path_buf(), false);
            recovered.query("note");
            let (items, coverage) = wait_until_finished(&recovered_events, Duration::from_secs(5));
            assert!(!coverage.is_partial());
            assert!(items.iter().any(|item| item.name == "local-note.txt"));
            assert!(items.iter().any(|item| item.name == "remote-note.txt"));
            assert_eq!(
                mount_lanes::responsiveness(&nas_dir),
                Responsiveness::Answering
            );
        },
    );
}

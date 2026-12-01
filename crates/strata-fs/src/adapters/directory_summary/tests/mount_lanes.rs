// SPDX-License-Identifier: MIT

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use gio::subclass::prelude::*;

use super::super::*;
use crate::{
    adapters::volume::{MountTable, mount_lanes, mount_watch},
    services::Responsiveness,
    test_support::{Gate, PrivateContext},
};

struct MockEntry {
    name: String,
    kind: gio::FileType,
    size: i64,
    child: Option<Arc<FolderConfig>>,
}

struct FolderConfig {
    uri: String,
    open_gate: Option<Arc<Gate>>,
    open_calls: Arc<AtomicUsize>,
    finished: Arc<AtomicBool>,
    entries: Vec<MockEntry>,
}

impl FolderConfig {
    fn new(uri: &str, open_gate: Option<Arc<Gate>>, entries: Vec<MockEntry>) -> Arc<Self> {
        Arc::new(Self {
            uri: uri.to_owned(),
            open_gate,
            open_calls: Arc::new(AtomicUsize::new(0)),
            finished: Arc::new(AtomicBool::new(false)),
            entries,
        })
    }

    fn file(name: &str, size: i64) -> MockEntry {
        MockEntry {
            name: name.to_owned(),
            kind: gio::FileType::Regular,
            size,
            child: None,
        }
    }

    fn dir(name: &str, child: Arc<Self>) -> MockEntry {
        MockEntry {
            name: name.to_owned(),
            kind: gio::FileType::Directory,
            size: 0,
            child: Some(child),
        }
    }
}

mod mock {
    use super::*;

    #[derive(Default)]
    pub struct ListingImp {
        pub(super) entries: Mutex<VecDeque<MockEntry>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ListingImp {
        const NAME: &'static str = "StrataTestSummaryListing";
        type Type = Listing;
        type ParentType = gio::FileEnumerator;
    }

    impl ObjectImpl for ListingImp {}

    impl FileEnumeratorImpl for ListingImp {
        fn next_file(
            &self,
            _: Option<&gio::Cancellable>,
        ) -> Result<Option<gio::FileInfo>, glib::Error> {
            let Some(entry) = self.entries.lock().expect("listing").pop_front() else {
                return Ok(None);
            };
            let info = gio::FileInfo::new();
            info.set_name(&entry.name);
            info.set_file_type(entry.kind);
            info.set_is_hidden(false);
            info.set_is_symlink(false);
            if entry.kind == gio::FileType::Regular {
                info.set_size(entry.size);
            }
            Ok(Some(info))
        }

        fn close(&self, _: Option<&gio::Cancellable>) -> (bool, Option<glib::Error>) {
            (true, None)
        }
    }

    #[derive(Default)]
    pub struct FolderImp {
        pub(super) config: OnceLock<Arc<FolderConfig>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FolderImp {
        const NAME: &'static str = "StrataTestSummaryFolder";
        type Type = Folder;
        type Interfaces = (gio::File,);
    }

    impl ObjectImpl for FolderImp {}

    impl FileImpl for FolderImp {
        fn dup(&self) -> gio::File {
            self.obj().clone().upcast()
        }

        fn hash(&self) -> u32 {
            0
        }

        fn equal(&self, other: &gio::File) -> bool {
            self.obj().upcast_ref::<gio::File>() == other
        }

        fn is_native(&self) -> bool {
            false
        }

        fn uri(&self) -> String {
            self.config
                .get()
                .map_or_else(String::new, |config| config.uri.clone())
        }

        fn parse_name(&self) -> String {
            self.uri()
        }

        fn basename(&self) -> Option<PathBuf> {
            Some(PathBuf::from("mock"))
        }

        fn path(&self) -> Option<PathBuf> {
            None
        }

        fn parent(&self) -> Option<gio::File> {
            None
        }

        fn resolve_relative_path(&self, relative_path: impl AsRef<Path>) -> gio::File {
            let name = relative_path.as_ref().to_string_lossy();
            let child = self
                .config
                .get()
                .and_then(|config| {
                    config
                        .entries
                        .iter()
                        .find(|entry| entry.name == name.as_ref())
                        .and_then(|entry| entry.child.clone())
                })
                .unwrap_or_else(|| {
                    FolderConfig::new(&format!("{}/{name}", self.uri()), None, vec![])
                });
            folder_for(child)
        }

        fn enumerate_children(
            &self,
            _: &str,
            _: gio::FileQueryInfoFlags,
            _: Option<&gio::Cancellable>,
        ) -> Result<gio::FileEnumerator, glib::Error> {
            let config = self.config.get().expect("config");
            config.open_calls.fetch_add(1, Ordering::AcqRel);
            if let Some(gate) = &config.open_gate {
                (gate.racer())();
            }
            config.finished.store(true, Ordering::Release);
            let entries = config
                .entries
                .iter()
                .map(|entry| MockEntry {
                    name: entry.name.clone(),
                    kind: entry.kind,
                    size: entry.size,
                    child: entry.child.clone(),
                })
                .collect();
            let listing: Listing = glib::Object::new();
            *listing.imp().entries.lock().expect("listing") = entries;
            Ok(listing.upcast())
        }
    }

    glib::wrapper! {
        pub struct Listing(ObjectSubclass<ListingImp>) @extends gio::FileEnumerator;
    }

    glib::wrapper! {
        pub struct Folder(ObjectSubclass<FolderImp>) @implements gio::File;
    }

    pub fn folder_for(config: Arc<FolderConfig>) -> gio::File {
        let folder: Folder = glib::Object::new();
        let _ = folder.imp().config.set(config);
        folder.upcast()
    }
}

fn pump_until(context: &PrivateContext, label: &str, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out waiting for {label}");
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn stalled_remote_mount_times_out_and_blocks_pileup_until_it_answers() {
    let gate = Arc::new(Gate::default());
    let stalled_uri = "sftp://strata-summary-stall.invalid/share";
    let stalled_config = FolderConfig::new(
        stalled_uri,
        Some(gate.clone()),
        vec![FolderConfig::file("report.bin", 42)],
    );
    let stalled_folder = mock::folder_for(stalled_config.clone());
    let authority = mount_lanes::authority(stalled_uri);

    let healthy_remote = mock::folder_for(FolderConfig::new(
        "sftp://strata-summary-healthy.invalid/share",
        None,
        vec![FolderConfig::file("ok.txt", 17)],
    ));
    let local_root = tempfile::tempdir().expect("local fixture");
    std::fs::write(local_root.path().join("local.txt"), b"hello").expect("local file");

    let context = PrivateContext::new();
    let limits = MeasurementLimits {
        max_depth: MAX_DEPTH,
        time_budget: TIME_BUDGET,
        io_timeout: mount_lanes::STALLED_AFTER + Duration::from_millis(200),
    };

    let first = context.block_on(summarize_directory_with_limits(
        &stalled_folder,
        limits,
        |_| {},
    ));
    let error = first.expect_err("a stalled root mount must time out instead of hanging");
    assert!(
        error.matches(gio::IOErrorEnum::TimedOut),
        "expected TimedOut, got {error}"
    );
    assert_eq!(stalled_config.open_calls.load(Ordering::Acquire), 1);
    assert_eq!(
        mount_lanes::remote_responsiveness(authority.clone()),
        Responsiveness::Stalled
    );

    let started = Instant::now();
    for attempt in 0..2 {
        let refused = context.block_on(summarize_directory(&stalled_folder));
        let err = refused.expect_err("a stalled lane must refuse follow-up walks immediately");
        assert!(
            err.matches(gio::IOErrorEnum::TimedOut),
            "attempt {attempt}: expected TimedOut, got {err}"
        );
    }
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "follow-up walks on a stalled lane must return at once"
    );
    assert_eq!(
        stalled_config.open_calls.load(Ordering::Acquire),
        1,
        "stalled follow-up walks must not pile up additional workers"
    );

    let remote_ok = context
        .block_on(summarize_directory(&healthy_remote))
        .expect("a healthy remote mount stays usable");
    assert_eq!(
        (remote_ok.total_size, remote_ok.visible_file_count),
        (17, 1)
    );
    assert!(!remote_ok.truncated());

    let local_ok = context
        .block_on(summarize_directory(&gio::File::for_path(local_root.path())))
        .expect("a healthy local folder stays exact");
    assert_eq!((local_ok.total_size, local_ok.visible_file_count), (5, 1));
    assert!(!local_ok.truncated());

    gate.release();
    pump_until(&context, "stalled worker to exit", || {
        stalled_config.finished.load(Ordering::Acquire)
    });
    for _ in 0..20 {
        context.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }

    let recovered = context
        .block_on(summarize_directory(&stalled_folder))
        .expect("a recovery probe should succeed once the mount answers again");
    assert_eq!(
        (recovered.total_size, recovered.visible_file_count),
        (42, 1)
    );
    assert!(!recovered.truncated());
    assert_eq!(stalled_config.open_calls.load(Ordering::Acquire), 2);
    assert_eq!(
        mount_lanes::remote_responsiveness(authority),
        Responsiveness::Answering
    );
}

#[test]
fn stalled_subdirectory_preserves_partial_progress_and_stops_walking_same_mount() {
    let gate = Arc::new(Gate::default());
    let base_uri = "sftp://strata-summary-sub.invalid/share";
    let stalled_a = FolderConfig::new(
        &format!("{base_uri}/stalled-a"),
        Some(gate.clone()),
        vec![FolderConfig::file("unreachable-a.bin", 999)],
    );
    let stalled_b = FolderConfig::new(
        &format!("{base_uri}/stalled-b"),
        Some(gate.clone()),
        vec![FolderConfig::file("unreachable-b.bin", 888)],
    );
    let root = mock::folder_for(FolderConfig::new(
        base_uri,
        None,
        vec![
            FolderConfig::file("first.txt", 100),
            FolderConfig::dir("stalled-a", stalled_a.clone()),
            FolderConfig::dir("stalled-b", stalled_b.clone()),
            FolderConfig::file("last.txt", 100),
        ],
    ));

    let context = PrivateContext::new();
    let limits = MeasurementLimits {
        max_depth: MAX_DEPTH,
        time_budget: TIME_BUDGET,
        io_timeout: Duration::from_millis(80),
    };
    let summary = context
        .block_on(summarize_directory_with_limits(&root, limits, |_| {}))
        .expect("a stalling subdirectory should return a partial summary, not a fatal error");

    assert!(summary.truncated());
    assert!(summary.issues.unreadable);
    assert!(
        !summary.issues.timed_out,
        "a mount stall must not be reported as the five-minute budget"
    );
    assert_eq!(summary.total_size, 100);
    assert_eq!(summary.visible_file_count, 1);
    assert_eq!(
        stalled_a.open_calls.load(Ordering::Acquire) + stalled_b.open_calls.load(Ordering::Acquire),
        1,
        "once a mount stalls mid-walk, sibling folders on that same mount must not be opened"
    );

    gate.release();
    pump_until(&context, "stalled subdirectory worker to exit", || {
        stalled_a.finished.load(Ordering::Acquire) || stalled_b.finished.load(Ordering::Acquire)
    });
}

#[test]
fn already_stalled_nested_mount_inside_local_folder_is_skipped_without_stalling_parent() {
    crate::test_support::isolated_test(
        "adapters::directory_summary::tests::mount_lanes::already_stalled_nested_mount_inside_local_folder_is_skipped_without_stalling_parent",
        || {
            let root = tempfile::tempdir().expect("fixture");
            let local_dir = root.path().join("local");
            let nas_dir = root.path().join("nas");
            std::fs::create_dir(&local_dir).expect("local subdir");
            std::fs::create_dir(&nas_dir).expect("nas subdir");
            std::fs::write(local_dir.join("keep.txt"), b"twelve bytes").expect("local file");
            std::fs::write(nas_dir.join("behind-stall.txt"), vec![b'x'; 999]).expect("nas file");

            let table = MountTable::parse(format!(
                "1 0 8:1 / / rw - ext4 /dev/root rw\n\
                 42 1 0:90 / {} rw - nfs4 nas:/export rw\n",
                nas_dir.display()
            ));
            mount_watch::publish_for_isolated_test(Some(table));

            let _stuck = mount_lanes::admit(&nas_dir, mount_lanes::Class::Interactive)
                .expect("admit nested mount");
            std::thread::sleep(mount_lanes::STALLED_AFTER + Duration::from_millis(200));
            assert_eq!(
                mount_lanes::responsiveness(&nas_dir),
                Responsiveness::Stalled
            );

            let started = Instant::now();
            let summary = PrivateContext::new()
                .block_on(summarize_directory(&gio::File::for_path(root.path())))
                .expect("a local folder with a stalled nested mount should still summarize");

            assert!(started.elapsed() < Duration::from_secs(1));
            assert!(summary.truncated());
            assert!(summary.issues.unreadable);
            assert!(!summary.issues.timed_out);
            assert_eq!(
                summary.total_size, 12,
                "local siblings must be counted while the stalled nested mount is skipped"
            );
            assert_eq!(summary.visible_file_count, 1);
            assert_eq!(summary.visible_folder_count, 2);
            assert_eq!(
                mount_lanes::responsiveness(&local_dir),
                Responsiveness::Answering,
                "a stalled nested mount must not trip the parent local mount's lane"
            );
            assert_eq!(
                mount_lanes::responsiveness(&nas_dir),
                Responsiveness::Stalled
            );
        },
    );
}

#[test]
fn cancelling_a_waiting_remote_walk_aborts_promptly_without_stalling_the_lane() {
    let gate = Arc::new(Gate::default());
    let uri = "sftp://strata-summary-cancel.invalid/share";
    let config = FolderConfig::new(
        uri,
        Some(gate.clone()),
        vec![FolderConfig::file("doc.txt", 7)],
    );
    let folder = mock::folder_for(config.clone());
    let authority = mount_lanes::authority(uri);
    let context = PrivateContext::new();

    context
        .with_thread_default(|| {
            let walking = folder.clone();
            let task = context.spawn_local(async move { summarize_directory(&walking).await });
            pump_until(&context, "remote open to reach the gate", || gate.reached());

            let started = Instant::now();
            task.abort();
            for _ in 0..10 {
                context.iteration(false);
            }
            assert!(
                started.elapsed() < Duration::from_secs(1),
                "cancelling a waiting walk must abort promptly without waiting for IO_TIMEOUT"
            );
            assert_eq!(
                mount_lanes::remote_responsiveness(authority.clone()),
                Responsiveness::Answering,
                "abandoning a waiting remote walk must withdraw its lane ticket"
            );

            gate.release();
            pump_until(&context, "cancelled worker to exit", || {
                config.finished.load(Ordering::Acquire)
            });
        })
        .expect("main context");

    let summary = context
        .block_on(summarize_directory(&folder))
        .expect("a follow-up walk should succeed after cancellation");
    assert_eq!((summary.total_size, summary.visible_file_count), (7, 1));
    assert!(!summary.truncated());
}

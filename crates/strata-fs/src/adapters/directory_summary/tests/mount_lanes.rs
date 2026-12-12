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

#[derive(Clone)]
struct MockEntry {
    name: String,
    kind: gio::FileType,
    size: i64,
    child: Option<Arc<FolderConfig>>,
}

struct FolderConfig {
    uri: String,
    open_gate: Option<Arc<Gate>>,
    open_calls: AtomicUsize,
    finished: AtomicBool,
    entries: Vec<MockEntry>,
}

impl FolderConfig {
    fn new(uri: &str, open_gate: Option<Arc<Gate>>, entries: Vec<MockEntry>) -> Arc<Self> {
        Arc::new(Self {
            uri: uri.into(),
            open_gate,
            open_calls: AtomicUsize::new(0),
            finished: AtomicBool::new(false),
            entries,
        })
    }
    fn file(name: &str, size: i64) -> MockEntry {
        MockEntry {
            name: name.into(),
            kind: gio::FileType::Regular,
            size,
            child: None,
        }
    }
    fn dir(name: &str, child: Arc<Self>) -> MockEntry {
        MockEntry {
            name: name.into(),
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
            let Some(e) = self.entries.lock().expect("l").pop_front() else {
                return Ok(None);
            };
            let info = gio::FileInfo::new();
            info.set_name(&e.name);
            info.set_file_type(e.kind);
            info.set_is_hidden(false);
            info.set_is_symlink(false);
            if e.kind == gio::FileType::Regular {
                info.set_size(e.size);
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
                .map_or_else(String::new, |c| c.uri.clone())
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
        fn resolve_relative_path(&self, rel: impl AsRef<Path>) -> gio::File {
            let name = rel.as_ref().to_string_lossy();
            let child = self
                .config
                .get()
                .and_then(|c| {
                    c.entries
                        .iter()
                        .find(|e| e.name == name.as_ref())
                        .and_then(|e| e.child.clone())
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
            let cfg = self.config.get().expect("cfg");
            cfg.open_calls.fetch_add(1, Ordering::AcqRel);
            if let Some(g) = &cfg.open_gate {
                (g.racer())();
            }
            cfg.finished.store(true, Ordering::Release);
            let l: Listing = glib::Object::new();
            *l.imp().entries.lock().expect("l") = cfg.entries.iter().cloned().collect();
            Ok(l.upcast())
        }
    }

    glib::wrapper! { pub struct Listing(ObjectSubclass<ListingImp>) @extends gio::FileEnumerator; }
    glib::wrapper! { pub struct Folder(ObjectSubclass<FolderImp>) @implements gio::File; }

    pub fn folder_for(cfg: Arc<FolderConfig>) -> gio::File {
        let f: Folder = glib::Object::new();
        let _ = f.imp().config.set(cfg);
        f.upcast()
    }
}

fn pump_until(ctx: &PrivateContext, ready: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out");
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn limits(io_timeout: Duration) -> MeasurementLimits {
    MeasurementLimits {
        max_depth: MAX_DEPTH,
        time_budget: TIME_BUDGET,
        io_timeout,
    }
}

#[test]
fn stalled_remote_mount_subdir_and_cancellation_isolate_and_recover() {
    let ctx = PrivateContext::new();

    // Stalled remote mount times out, refuses pileup, keeps healthy remote working, and recovers.
    let gate = Arc::new(Gate::default());
    let uri = "sftp://strata-summary-stall.invalid/share";
    let cfg = FolderConfig::new(
        uri,
        Some(gate.clone()),
        vec![FolderConfig::file("r.bin", 42)],
    );
    let stalled = mock::folder_for(cfg.clone());
    let auth = mount_lanes::authority(uri);
    let healthy = mock::folder_for(FolderConfig::new(
        "sftp://strata-summary-healthy.invalid/share",
        None,
        vec![FolderConfig::file("ok.txt", 17)],
    ));
    let stall_lim = limits(mount_lanes::STALLED_AFTER + Duration::from_millis(200));
    let err = ctx
        .block_on(summarize_directory_with_limits(&stalled, stall_lim, |_| {}))
        .expect_err("timeout");
    assert!(err.matches(gio::IOErrorEnum::TimedOut));
    assert_eq!(cfg.open_calls.load(Ordering::Acquire), 1);
    assert_eq!(
        mount_lanes::remote_responsiveness(auth.clone()),
        Responsiveness::Stalled
    );
    let refused = ctx
        .block_on(summarize_directory(&stalled))
        .expect_err("refused");
    assert!(refused.matches(gio::IOErrorEnum::TimedOut));
    assert_eq!(cfg.open_calls.load(Ordering::Acquire), 1);
    assert_eq!(
        ctx.block_on(summarize_directory(&healthy))
            .expect("ok")
            .total_size,
        17
    );
    gate.release();
    pump_until(&ctx, || cfg.finished.load(Ordering::Acquire));
    for _ in 0..20 {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(
        ctx.block_on(summarize_directory(&stalled))
            .expect("rec")
            .total_size,
        42
    );
    assert_eq!(
        mount_lanes::remote_responsiveness(auth),
        Responsiveness::Answering
    );

    // Stalled subdir preserves partial progress and avoids opening sibling subdirs on same mount.
    let sgate = Arc::new(Gate::default());
    let base = "sftp://strata-summary-sub.invalid/share";
    let a = FolderConfig::new(
        &format!("{base}/a"),
        Some(sgate.clone()),
        vec![FolderConfig::file("a.bin", 999)],
    );
    let b = FolderConfig::new(
        &format!("{base}/b"),
        Some(sgate.clone()),
        vec![FolderConfig::file("b.bin", 888)],
    );
    let root = mock::folder_for(FolderConfig::new(
        base,
        None,
        vec![
            FolderConfig::file("first.txt", 100),
            FolderConfig::dir("a", a.clone()),
            FolderConfig::dir("b", b.clone()),
            FolderConfig::file("last.txt", 100),
        ],
    ));
    let s = ctx
        .block_on(summarize_directory_with_limits(
            &root,
            limits(Duration::from_millis(80)),
            |_| {},
        ))
        .expect("partial");
    assert!(s.issues.unreadable && !s.issues.timed_out);
    assert_eq!(s.total_size, 100);
    assert_eq!(
        a.open_calls.load(Ordering::Acquire) + b.open_calls.load(Ordering::Acquire),
        1
    );
    sgate.release();
    pump_until(&ctx, || {
        a.finished.load(Ordering::Acquire) || b.finished.load(Ordering::Acquire)
    });

    // Cancelling a waiting remote walk aborts promptly without stalling the lane.
    let cgate = Arc::new(Gate::default());
    let curi = "sftp://strata-summary-cancel.invalid/share";
    let ccfg = FolderConfig::new(
        curi,
        Some(cgate.clone()),
        vec![FolderConfig::file("doc.txt", 7)],
    );
    let cfolder = mock::folder_for(ccfg.clone());
    ctx.with_thread_default(|| {
        let w = cfolder.clone();
        let task = ctx.spawn_local(async move { summarize_directory(&w).await });
        pump_until(&ctx, || cgate.reached());
        task.abort();
        for _ in 0..10 {
            ctx.iteration(false);
        }
        assert_eq!(
            mount_lanes::remote_responsiveness(mount_lanes::authority(curi)),
            Responsiveness::Answering
        );
        cgate.release();
        pump_until(&ctx, || ccfg.finished.load(Ordering::Acquire));
    })
    .expect("ctx");
    assert_eq!(
        ctx.block_on(summarize_directory(&cfolder))
            .expect("ok")
            .total_size,
        7
    );
}

#[test]
fn already_stalled_nested_mount_inside_local_folder_is_skipped_without_stalling_parent() {
    crate::test_support::isolated_test(
        "adapters::directory_summary::tests::mount_lanes::already_stalled_nested_mount_inside_local_folder_is_skipped_without_stalling_parent",
        || {
            let root = tempfile::tempdir().expect("fixture");
            let (local_dir, nas_dir) = (root.path().join("local"), root.path().join("nas"));
            std::fs::create_dir(&local_dir).expect("l");
            std::fs::create_dir(&nas_dir).expect("n");
            std::fs::write(local_dir.join("keep.txt"), b"twelve bytes").expect("f");
            std::fs::write(nas_dir.join("behind.txt"), vec![b'x'; 999]).expect("f");
            mount_watch::publish_for_isolated_test(Some(MountTable::parse(format!(
                "1 0 8:1 / / rw - ext4 /dev/root rw\n42 1 0:90 / {} rw - nfs4 nas:/export rw\n",
                nas_dir.display()
            ))));
            let _stuck =
                mount_lanes::admit(&nas_dir, mount_lanes::Class::Interactive).expect("admit");
            std::thread::sleep(mount_lanes::STALLED_AFTER + Duration::from_millis(200));
            let s = PrivateContext::new()
                .block_on(summarize_directory(&gio::File::for_path(root.path())))
                .expect("summary");
            assert!(s.issues.unreadable && s.total_size == 12 && s.visible_file_count == 1);
            assert_eq!(
                mount_lanes::responsiveness(&local_dir),
                Responsiveness::Answering
            );
            assert_eq!(
                mount_lanes::responsiveness(&nas_dir),
                Responsiveness::Stalled
            );

            let reads = |path: &Path| WalkMounts::under(&gio::File::for_path(path)).parallel_reads;
            assert_eq!(
                [reads(&local_dir), reads(root.path()), reads(&nas_dir)],
                [PARALLEL_DIRECTORIES, 0, 0],
                "folder reads overlap only on one local filesystem"
            );
        },
    );
}

#[test]
fn kernel_pseudo_filesystems_are_skipped_while_tmpfs_and_automounts_stay_measured() {
    crate::test_support::isolated_test(
        "adapters::directory_summary::tests::mount_lanes::kernel_pseudo_filesystems_are_skipped_while_tmpfs_and_automounts_stay_measured",
        || {
            let root = tempfile::tempdir().expect("fixture");
            let proc_dir = root.path().join("proc");
            let sys_dir = root.path().join("sys");
            let tmp_dir = root.path().join("tmp");
            let boot_dir = root.path().join("boot");
            std::fs::create_dir(&proc_dir).expect("proc");
            std::fs::create_dir(&sys_dir).expect("sys");
            std::fs::create_dir(&tmp_dir).expect("tmp");
            std::fs::create_dir(&boot_dir).expect("boot");
            std::fs::write(root.path().join("real.bin"), vec![1u8; 300]).expect("real");
            std::fs::write(proc_dir.join("kcore"), vec![2u8; 10_000]).expect("kcore");
            std::fs::write(sys_dir.join("resource"), vec![3u8; 5_000]).expect("resource");
            std::fs::write(tmp_dir.join("scratch.bin"), vec![4u8; 200]).expect("scratch");
            std::fs::write(boot_dir.join("kernel.img"), vec![5u8; 700]).expect("kernel");

            mount_watch::publish_for_isolated_test(Some(MountTable::parse(format!(
                "1 0 8:1 / / rw - ext4 /dev/root rw\n\
                 2 1 0:20 / {} rw - proc proc rw\n\
                 3 1 0:21 / {} rw - sysfs sysfs rw\n\
                 4 1 0:22 / {} rw - tmpfs tmpfs rw\n\
                 5 1 0:23 / {boot} rw - autofs systemd-1 rw\n\
                 6 5 8:2 / {boot} rw - vfat /dev/sda1 rw\n",
                proc_dir.display(),
                sys_dir.display(),
                tmp_dir.display(),
                boot = boot_dir.display(),
            ))));

            let ctx = PrivateContext::new();
            let parent = ctx
                .block_on(summarize_directory(&gio::File::for_path(root.path())))
                .expect("parent summary");
            assert!(!parent.truncated());
            assert_eq!(parent.total_size, 1200);
            assert_eq!(parent.visible_file_count, 3);
            assert_eq!(parent.visible_folder_count, 4);

            let direct_proc = ctx
                .block_on(summarize_directory(&gio::File::for_path(&proc_dir)))
                .expect("proc summary");
            assert!(!direct_proc.truncated());
            assert_eq!(direct_proc.total_size, 0);
            assert_eq!(direct_proc.visible_file_count, 1);
        },
    );
}

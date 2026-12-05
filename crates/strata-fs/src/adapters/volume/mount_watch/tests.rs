// SPDX-License-Identifier: MIT

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use super::{Source, Wake, Watcher};
use crate::adapters::volume::{
    MountKey, MountTable, forget_test_mount_capabilities, learn_mount_capability,
    mount_capabilities, mount_capabilities::forget_mount_capabilities,
};

const ROOT_ONLY: &str = "1 0 8:1 / / rw - ext4 /dev/root rw\n";
const WITH_SHARE: &str =
    "1 0 8:1 / / rw - ext4 /dev/root rw\n900 1 0:90 / /mnt/share rw - nfs4 server:/export rw\n";

struct Fake {
    text: Arc<Mutex<&'static str>>,
    reads: Arc<AtomicUsize>,
    wakes: mpsc::Receiver<Option<Wake>>,
    waker: mpsc::Sender<Option<Wake>>,
}

impl Source for Fake {
    fn read(&mut self) -> Vec<u8> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.text.lock().expect("text").as_bytes().to_vec()
    }
    fn wait(&mut self) -> Option<Wake> {
        self.wakes.recv().ok().flatten()
    }
    fn settle(&mut self) {}
    fn waker(&self) -> Box<dyn Fn() + Send + Sync> {
        let w = self.waker.clone();
        Box::new(move || {
            let _ = w.send(Some(Wake::Asked));
        })
    }
}

type FakeHarness = (
    Fake,
    Arc<Mutex<&'static str>>,
    Arc<AtomicUsize>,
    mpsc::Sender<Option<Wake>>,
);

fn fake(text: &'static str) -> FakeHarness {
    let text = Arc::new(Mutex::new(text));
    let reads = Arc::new(AtomicUsize::new(0));
    let (waker, wakes) = mpsc::channel();
    (
        Fake {
            text: text.clone(),
            reads: reads.clone(),
            wakes,
            waker: waker.clone(),
        },
        text,
        reads,
        waker,
    )
}

fn shares(t: &MountTable) -> bool {
    t.is_remote_share(Path::new("/mnt/share/folder"))
}

fn fresh(watcher: &Arc<Watcher>) -> MountTable {
    let (tx, rx) = mpsc::channel();
    let w = watcher.clone();
    std::thread::spawn(move || {
        let _ = tx.send(futures_lite::future::block_on(w.fresh()));
    });
    rx.recv_timeout(Duration::from_secs(10)).expect("fresh")
}

#[test]
fn watcher_publishes_only_on_change_reads_on_demand_and_falls_back_when_stopped() {
    static PUBLISHED: AtomicUsize = AtomicUsize::new(0);
    let (src, text, reads, wake) = fake(ROOT_ONLY);
    let watcher = Watcher::start(src, || {
        PUBLISHED.fetch_add(1, Ordering::SeqCst);
    });
    assert!(!shares(&watcher.latest()));

    *text.lock().expect("t") = WITH_SHARE;
    wake.send(Some(Wake::Changed)).expect("wake");
    let deadline = Instant::now() + Duration::from_secs(10);
    while PUBLISHED.load(Ordering::SeqCst) != 1 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(shares(&watcher.latest()));

    wake.send(Some(Wake::Changed)).expect("wake");
    while reads.load(Ordering::SeqCst) < 3 {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(shares(&fresh(&watcher)) && PUBLISHED.load(Ordering::SeqCst) == 1);

    // Fresh reads on demand without an external wake.
    let (src2, text2, _, _) = fake(ROOT_ONLY);
    let w2 = Watcher::start(src2, || {});
    *text2.lock().expect("t") = WITH_SHARE;
    assert!(!shares(&w2.latest()) && shares(&fresh(&w2)) && shares(&w2.latest()));

    // Stopped watcher answers with its last known table.
    let (src3, text3, _, wake3) = fake(WITH_SHARE);
    let w3 = Watcher::start(src3, || {});
    wake3.send(None).expect("stop");
    *text3.lock().expect("t") = ROOT_ONLY;
    assert!(shares(&fresh(&w3)) && shares(&fresh(&w3)));

    // Publishing forgets learned capabilities only for real Device mounts, not Test scopes.
    let (real, scoped) = (MountKey::Device(u64::MAX - 9), MountKey::Test(u64::MAX - 9));
    for key in [real, scoped] {
        learn_mount_capability(key, |c| c.hard_links = Some(false));
    }
    forget_mount_capabilities();
    assert_eq!(
        (
            mount_capabilities(real).hard_links,
            mount_capabilities(scoped).hard_links
        ),
        (None, Some(false))
    );
    forget_test_mount_capabilities(u64::MAX - 9);
}

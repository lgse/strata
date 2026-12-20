// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use strata_components::thumbnails::Outcome;
use strata_fs::adapters::thumbnail_cache;
use strata_preview::sandbox::{Cancellation, browser::Thumbnail};

use super::{
    MAX_PERSIST_QUEUE, TestStoreGuard, enqueue, install_test_store, pending_len, wait_idle,
};
use crate::{
    test_support::{PATIENCE, in_own_process},
    thumbnails::{
        Job, Kind, Made, Source, Target, decode, install_test_png_render, pool_counts,
        set_worker_limit, submit,
    },
};

type PersistState = (Mutex<(usize, bool, Vec<i64>)>, Condvar);

struct PersistGate(
    Arc<PersistState>,
    #[expect(dead_code, reason = "held for Drop")] TestStoreGuard,
);

impl PersistGate {
    fn blocked() -> Self {
        let state = Arc::new((Mutex::new((0_usize, false, Vec::new())), Condvar::new()));
        let s = Arc::clone(&state);
        let guard = install_test_store(move |_, mtime| {
            let mut g = s.0.lock().unwrap_or_else(|p| p.into_inner());
            g.0 += 1;
            s.1.notify_all();
            while !g.1 {
                g = s.1.wait(g).unwrap_or_else(|p| p.into_inner());
            }
            g.2.push(mtime);
        });
        Self(state, guard)
    }
    fn wait_started(&self) -> bool {
        let deadline = Instant::now() + PATIENCE;
        let mut g = self.0.0.lock().unwrap_or_else(|p| p.into_inner());
        while g.0 == 0 {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            g = self
                .0
                .1
                .wait_timeout(g, rem)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        true
    }
    fn release(&self) {
        let mut g = self.0.0.lock().unwrap_or_else(|p| p.into_inner());
        g.1 = true;
        self.0.1.notify_all();
    }
    fn stored(&self) -> Vec<i64> {
        self.0.0.lock().unwrap_or_else(|p| p.into_inner()).2.clone()
    }
}

impl Drop for PersistGate {
    fn drop(&mut self) {
        self.release();
    }
}

fn pixel() -> thumbnail_cache::Canonical {
    thumbnail_cache::canonical(&image::DynamicImage::new_rgba8(1, 1)).expect("canonical")
}

fn drive_until(pred: impl Fn() -> bool) -> bool {
    let ctx = glib::MainContext::default();
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        if !ctx.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    pred()
}

fn submit_file(path: PathBuf, delivered: &Rc<RefCell<Vec<(PathBuf, Made)>>>) {
    let (p, d) = (path.clone(), Rc::clone(delivered));
    submit(Job {
        target: Target {
            source: Source::File(path),
            kind: Kind::Image,
        },
        edge: 64,
        cancellation: Cancellation::default(),
        done: Box::new(move |m| d.borrow_mut().push((p, m))),
    });
}

#[test]
fn persist_queue_overflow_nonblocking_delivery_and_freedesktop_cache() {
    let cache = tempfile::tempdir().expect("cache");
    in_own_process(
        "thumbnails::persist::tests::persist_queue_overflow_nonblocking_delivery_and_freedesktop_cache",
        &[("XDG_CACHE_HOME", cache.path().as_os_str())],
        || {
            // 1) Queue overflow drops oldest pending writes, keeps in-flight + newest, restarts after idle.
            {
                let gate = PersistGate::blocked();
                enqueue(PathBuf::from("/thumbs/0.png"), 0, pixel());
                assert!(gate.wait_started());
                let total = MAX_PERSIST_QUEUE + 10;
                for i in 1..=total {
                    enqueue(PathBuf::from(format!("/thumbs/{i}.png")), i as i64, pixel());
                }
                assert_eq!(pending_len(), MAX_PERSIST_QUEUE);
                gate.release();
                assert!(wait_idle(PATIENCE));
                let mut exp = vec![0_i64];
                exp.extend((11..=total).map(|i| i as i64));
                assert_eq!(gate.stored(), exp);
                enqueue(
                    PathBuf::from("/thumbs/after.png"),
                    (total + 1) as i64,
                    pixel(),
                );
                assert!(wait_idle(PATIENCE) && gate.stored().last() == Some(&((total + 1) as i64)));
            }

            let valid_png = crate::thumbnails::tests::encode_png(48, 32);

            // 2) Blocked persistence does not block delivery or single render slot.
            {
                set_worker_limit(1);
                let gate = PersistGate::blocked();
                let png = valid_png.clone();
                let _r = install_test_png_render(move |_, _| {
                    Ok(Thumbnail {
                        png: png.clone(),
                        metadata: None,
                    })
                });
                let dir = tempfile::tempdir().expect("dir");
                let delivered = Rc::new(RefCell::new(Vec::new()));
                for i in 0..3 {
                    let p = dir.path().join(format!("img-{i}.png"));
                    std::fs::write(&p, b"raw").expect("w");
                    submit_file(p, &delivered);
                }
                assert!(drive_until(
                    || delivered.borrow().len() == 3 && pool_counts() == (0, 0, 0, 0)
                ));
                assert!(gate.wait_started() && gate.stored().is_empty());
                gate.release();
                assert!(wait_idle(PATIENCE) && gate.stored().len() == 3);
            }

            // 3) Valid PNG persists to FreeDesktop cache; corrupt PNG fails without caching.
            set_worker_limit(2);
            let _r = install_test_png_render(move |p: &Path, _| {
                let png = if p.file_name().is_some_and(|n| n == "good.png") {
                    valid_png.clone()
                } else {
                    b"bad".to_vec()
                };
                Ok(Thumbnail {
                    png,
                    metadata: None,
                })
            });
            let dir = tempfile::tempdir().expect("dir");
            let (good, corrupt) = (dir.path().join("good.png"), dir.path().join("corrupt.png"));
            std::fs::write(&good, b"g").expect("w");
            std::fs::write(&corrupt, b"c").expect("w");
            let delivered = Rc::new(RefCell::new(Vec::new()));
            submit_file(good.clone(), &delivered);
            submit_file(corrupt.clone(), &delivered);
            assert!(
                drive_until(|| delivered.borrow().len() == 2 && pool_counts() == (0, 0, 0, 0))
                    && wait_idle(PATIENCE)
            );
            let res = delivered.borrow();
            assert!(matches!(
                res.iter().find(|(p, _)| p == &good).unwrap().1.outcome,
                Outcome::Ready {
                    width: 48,
                    height: 32,
                    ..
                }
            ));
            assert_eq!(
                res.iter().find(|(p, _)| p == &corrupt).unwrap().1.outcome,
                Outcome::Failed
            );
            let mtime = |p: &Path| std::fs::metadata(p).unwrap().mtime();
            let cached = thumbnail_cache::lookup(&good, mtime(&good)).expect("cached");
            assert!(
                matches!(decode(&cached, 1024), Outcome::Ready { width: 256, .. })
                    && thumbnail_cache::lookup(&corrupt, mtime(&corrupt)).is_none()
            );
        },
    );
}

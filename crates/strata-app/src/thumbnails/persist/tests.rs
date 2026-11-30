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

const MODULE: &str = "thumbnails::persist::tests";

struct GateState {
    started: usize,
    released: bool,
    stored: Vec<(PathBuf, i64, Vec<u8>)>,
}

struct PersistGate {
    state: Arc<(Mutex<GateState>, Condvar)>,
    _guard: TestStoreGuard,
}

impl PersistGate {
    fn blocked() -> Self {
        let state = Arc::new((
            Mutex::new(GateState {
                started: 0,
                released: false,
                stored: Vec::new(),
            }),
            Condvar::new(),
        ));
        let hook_state = Arc::clone(&state);
        let guard = install_test_store(move |path, mtime, png| {
            let (lock, changed) = &*hook_state;
            let mut guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
            guard.started += 1;
            changed.notify_all();
            while !guard.released {
                guard = changed
                    .wait(guard)
                    .unwrap_or_else(|poison| poison.into_inner());
            }
            guard.stored.push((path.to_path_buf(), mtime, png.to_vec()));
        });
        Self {
            state,
            _guard: guard,
        }
    }

    fn wait_started(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let (lock, changed) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        while guard.started == 0 {
            let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            guard = changed
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        }
        true
    }

    fn release(&self) {
        let (lock, changed) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
        guard.released = true;
        changed.notify_all();
    }

    fn stored(&self) -> Vec<(PathBuf, i64, Vec<u8>)> {
        let (lock, _) = &*self.state;
        lock.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .stored
            .clone()
    }
}

impl Drop for PersistGate {
    fn drop(&mut self) {
        self.release();
    }
}

fn encode_png() -> Vec<u8> {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(48, 32, image::Rgba([40, 160, 210, 255]));
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode png");
    png
}

fn drive_until(predicate: impl Fn() -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + PATIENCE;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    predicate()
}

fn submit_file(path: PathBuf, delivered: &Rc<RefCell<Vec<(PathBuf, Made)>>>) {
    let record_path = path.clone();
    let delivered = Rc::clone(delivered);
    submit(Job {
        target: Target {
            source: Source::File(path),
            kind: Kind::Image,
        },
        edge: 64,
        cancellation: Cancellation::default(),
        done: Box::new(move |made| delivered.borrow_mut().push((record_path, made))),
    });
}

#[test]
fn overflowing_queue_drops_oldest_pending_writes_and_keeps_newest() {
    in_own_process(
        &format!("{MODULE}::overflowing_queue_drops_oldest_pending_writes_and_keeps_newest"),
        &[],
        || {
            let gate = PersistGate::blocked();

            // Hold job 0 in flight inside the background store worker.
            enqueue(PathBuf::from("/thumbs/0.png"), 0, vec![0]);
            assert!(
                gate.wait_started(PATIENCE),
                "persist worker started first job"
            );

            // Enqueue more than MAX_PERSIST_QUEUE pending jobs while the worker is blocked.
            let overflow = 10_usize;
            let total_pending = MAX_PERSIST_QUEUE + overflow;
            for index in 1..=total_pending {
                enqueue(
                    PathBuf::from(format!("/thumbs/{index}.png")),
                    index as i64,
                    vec![index as u8],
                );
            }
            assert_eq!(
                pending_len(),
                MAX_PERSIST_QUEUE,
                "pending queue stays bounded at MAX_PERSIST_QUEUE"
            );

            gate.release();
            assert!(wait_idle(PATIENCE), "persist worker drained");

            let stored_mtimes: Vec<i64> = gate
                .stored()
                .into_iter()
                .map(|(_, mtime, _)| mtime)
                .collect();
            let mut expected = vec![0_i64];
            expected.extend(((overflow + 1)..=total_pending).map(|index| index as i64));
            assert_eq!(
                stored_mtimes, expected,
                "oldest pending entries dropped while keeping in-flight job and newest {MAX_PERSIST_QUEUE}"
            );

            // Enqueuing after idle restarts the pump cleanly.
            let after_idle = (total_pending + 1) as i64;
            enqueue(PathBuf::from("/thumbs/after.png"), after_idle, vec![99]);
            assert!(wait_idle(PATIENCE), "persist worker restarted and drained");
            assert_eq!(
                gate.stored().last().map(|(_, mtime, _)| *mtime),
                Some(after_idle)
            );
        },
    );
}

#[test]
fn blocked_disk_persistence_does_not_delay_delivery_or_hold_render_slots() {
    let cache = tempfile::tempdir().expect("cache dir");
    in_own_process(
        &format!("{MODULE}::blocked_disk_persistence_does_not_delay_delivery_or_hold_render_slots"),
        &[("XDG_CACHE_HOME", cache.path().as_os_str())],
        || {
            set_worker_limit(1);
            let gate = PersistGate::blocked();
            let png = encode_png();
            let _render = install_test_png_render(move |_path, _cancel| {
                Ok(Thumbnail {
                    png: png.clone(),
                    metadata: None,
                })
            });

            let dir = tempfile::tempdir().expect("fixture dir");
            let delivered: Rc<RefCell<Vec<(PathBuf, Made)>>> = Rc::new(RefCell::new(Vec::new()));
            let mut paths = Vec::new();
            for index in 0..3 {
                let path = dir.path().join(format!("img-{index}.png"));
                std::fs::write(&path, b"raw image").expect("write fixture");
                paths.push(path.clone());
                submit_file(path, &delivered);
            }

            assert!(
                drive_until(|| delivered.borrow().len() == 3 && pool_counts() == (0, 0, 0, 0)),
                "all thumbnails deliver and free the single render slot while persistence is blocked; delivered={}, pool={:?}",
                delivered.borrow().len(),
                pool_counts()
            );
            for (path, made) in delivered.borrow().iter() {
                assert!(
                    matches!(
                        made.outcome,
                        Outcome::Ready {
                            width: 48,
                            height: 32,
                            ..
                        }
                    ),
                    "expected ready thumbnail for {}",
                    path.display()
                );
            }

            assert!(
                gate.wait_started(PATIENCE),
                "persist worker is actively blocked on the first write"
            );
            assert!(
                gate.stored().is_empty(),
                "delivery finished before any disk store completed"
            );

            gate.release();
            assert!(wait_idle(PATIENCE), "persist worker drained after release");
            let delivered_paths: Vec<PathBuf> = delivered
                .borrow()
                .iter()
                .map(|(path, _)| path.clone())
                .collect();
            let persisted: Vec<PathBuf> =
                gate.stored().into_iter().map(|(path, _, _)| path).collect();
            assert_eq!(
                persisted, delivered_paths,
                "single-worker renders persist in delivery order"
            );
            let mut sorted_persisted = persisted;
            sorted_persisted.sort();
            paths.sort();
            assert_eq!(sorted_persisted, paths);
        },
    );
}

#[test]
fn rendered_thumbnail_persists_asynchronously_to_freedesktop_cache_and_skips_corrupt_png() {
    let cache = tempfile::tempdir().expect("cache dir");
    in_own_process(
        &format!(
            "{MODULE}::rendered_thumbnail_persists_asynchronously_to_freedesktop_cache_and_skips_corrupt_png"
        ),
        &[("XDG_CACHE_HOME", cache.path().as_os_str())],
        || {
            let valid_png = encode_png();
            let _render = install_test_png_render(move |path: &Path, _cancel| {
                let png = if path.file_name().is_some_and(|name| name == "good.png") {
                    valid_png.clone()
                } else {
                    b"not a png".to_vec()
                };
                Ok(Thumbnail {
                    png,
                    metadata: None,
                })
            });

            let dir = tempfile::tempdir().expect("fixture dir");
            let good = dir.path().join("good.png");
            let corrupt = dir.path().join("corrupt.png");
            std::fs::write(&good, b"good").expect("write good fixture");
            std::fs::write(&corrupt, b"corrupt").expect("write corrupt fixture");
            let good_mtime = std::fs::metadata(&good).expect("good metadata").mtime();
            let corrupt_mtime = std::fs::metadata(&corrupt)
                .expect("corrupt metadata")
                .mtime();

            let delivered: Rc<RefCell<Vec<(PathBuf, Made)>>> = Rc::new(RefCell::new(Vec::new()));
            submit_file(good.clone(), &delivered);
            submit_file(corrupt.clone(), &delivered);

            assert!(
                drive_until(|| delivered.borrow().len() == 2 && pool_counts() == (0, 0, 0, 0)),
                "both jobs settled"
            );
            assert!(wait_idle(PATIENCE), "async disk persistence finished");

            let results = delivered.borrow();
            let (_, good_made) = results
                .iter()
                .find(|(path, _)| path == &good)
                .expect("good result");
            assert!(matches!(
                good_made.outcome,
                Outcome::Ready {
                    width: 48,
                    height: 32,
                    ..
                }
            ));
            let (_, corrupt_made) = results
                .iter()
                .find(|(path, _)| path == &corrupt)
                .expect("corrupt result");
            assert_eq!(corrupt_made.outcome, Outcome::Failed);

            let cached = thumbnail_cache::lookup(&good, good_mtime)
                .expect("valid render written asynchronously to FreeDesktop disk cache");
            assert!(matches!(decode(&cached, 64), Outcome::Ready { .. }));
            assert!(
                thumbnail_cache::lookup(&corrupt, corrupt_mtime).is_none(),
                "corrupt PNG was not persisted to disk cache"
            );
        },
    );
}

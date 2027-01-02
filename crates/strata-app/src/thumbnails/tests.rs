// SPDX-License-Identifier: MIT

use std::{
    cell::Cell,
    os::unix::fs::MetadataExt,
    rc::Rc,
    sync::{Arc, Condvar, Mutex, mpsc},
    time::{Duration, Instant},
};

use strata_components::{
    contract::{EntryId, EntryKind, EntrySource, ListEntry, ListSource, ThumbKey},
    thumbnails::{Outcome, Settings, State, Step, ThumbnailStore, ViewerId, Viewport},
};
use strata_core::{
    file_activity::{self, HELD_FOR_OPERATION, OperationScope},
    model::{FileEntry, Location, MetadataValue},
};
use strata_fs::adapters::{ActiveOperation, thumbnail_cache};
use strata_platform::glib_loop::GlibLoop;
use strata_preview::sandbox::{Cancellation, browser};

use super::{Job, Kind, Pool, Queued, READERS, Source, Start, Target, Viewer, decode, made};
use crate::{
    listing::{Column, Edit, Row},
    slots::{Ids, Inbox},
    test_support::{
        PATIENCE, in_own_process,
        view::{Shape, hosted_in, open},
    },
};

mod non_native;

fn photo_at(index: u64) -> ListSource {
    let mut e = ListEntry::new(EntryId::new(index), "photo.png", EntryKind::File, "");
    e.thumbnail = Some(ThumbKey::new(index));
    ListSource::new(vec![e])
}
fn one_req(
    v: &mut Viewer,
    s: &mut ThumbnailStore,
    idx: u64,
    now: f64,
) -> strata_components::thumbnails::Ticket {
    let id = v.id().unwrap_or_else(|| {
        let _ = v.take_requests(s, now);
        v.id().expect("id")
    });
    s.sync(id, &photo_at(idx), Viewport::new(0..1, Step::new(64)));
    let t = v.take_requests(s, now)[0].ticket;
    v.pending.insert(t, Cancellation::default());
    t
}
fn red(w: u32) -> Outcome {
    Outcome::Ready {
        width: w,
        height: w,
        rgba: [255, 0, 0, 255].repeat((w * w) as usize),
    }
}
pub(crate) fn pngs_in(directory: &std::path::Path) -> usize {
    std::fs::read_dir(directory).map_or(0, |entries| {
        entries
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "png"))
            .count()
    })
}
/// Off the interface thread, as file calls must be.
pub(crate) fn cache_thumbnail(file: &std::path::Path) {
    let png = encode_png(48, 32);
    std::thread::scope(|scope| {
        scope.spawn(|| thumbnail_cache::store(file, 1, &png));
    });
}
pub(crate) fn has_cached_thumbnail(file: &std::path::Path) -> bool {
    std::thread::scope(|scope| {
        scope
            .spawn(|| thumbnail_cache::lookup(file, 1).is_some())
            .join()
            .unwrap()
    })
}
pub(crate) fn encode_png(w: u32, h: u32) -> Vec<u8> {
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(w, h, image::Rgba([40, 160, 210, 255]))
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("png");
    png
}
fn photos(filled: bool, ids: &Ids) -> Vec<Row> {
    let (m, s) = if filled {
        (MetadataValue::Known(1), MetadataValue::Known(10))
    } else {
        (MetadataValue::Unknown, MetadataValue::Unknown)
    };
    (0..3)
        .map(|i| {
            let name = format!("photo-{i}.png");
            Row::of(
                FileEntry {
                    size: s.clone(),
                    modified_unix_seconds: m.clone(),
                    ..crate::test_support::remote::remote_file_entry(
                        Location::local(format!("/photos/{name}")),
                        &name,
                    )
                },
                ids,
            )
        })
        .collect()
}

#[derive(Debug, PartialEq)]
enum S {
    Read,
    Render(Kind),
}

fn check_pool(
    lim: usize,
    run: &[Kind],
    rds: usize,
    rnds: &[Kind],
    canc: usize,
    room: usize,
    want: Option<S>,
) {
    let q = |kind| Queued {
        job: Job {
            target: Target {
                source: Source::File("f".into()),
                kind,
            },
            edge: 64,
            cancellation: Cancellation::default(),
            done: Box::new(|_| {}),
        },
        modified: None,
    };
    let mut pool = Pool::default();
    for &k in run {
        pool.count(k, true);
    }
    pool.reads.extend((0..rds).map(|_| q(Kind::Image)));
    pool.renders.extend(rnds.iter().map(|&k| q(k)));
    for item in pool.reads.iter().chain(&pool.renders).take(canc) {
        item.job.cancellation.cancel();
    }
    assert_eq!(pool.room(lim), room);
    let got = pool.next(lim).map(|st| match st {
        Start::Read(_) => S::Read,
        Start::Render(x) => S::Render(x.job.target.kind),
    });
    assert_eq!(got, want);
}

#[test]
fn thumbnail_decode_preserves_tagged_samples_and_rejects_bad_input() {
    let mut png = encode_png(2, 1);
    // Display P3 cICP chunk (including length and CRC) immediately after IHDR.
    png.splice(
        33..33,
        [
            0, 0, 0, 4, b'c', b'I', b'C', b'P', 12, 13, 0, 1, 110, 3, 227, 239,
        ],
    );
    assert_eq!(
        decode(&png, 2),
        Outcome::Ready {
            width: 2,
            height: 1,
            rgba: [40, 160, 210, 255].repeat(2),
        }
    );
    png[29] ^= 1; // IHDR CRC
    assert_eq!(decode(&png, 2), Outcome::Failed);
    let too_wide = thumbnail_cache::MAX_CACHED_DIMENSION + 1;
    assert_eq!(decode(&encode_png(too_wide, 1), 96), Outcome::Failed);
}

#[test]
fn foreign_high_depth_thumbnail_is_resized_before_quantization() {
    let pixels =
        image::ImageBuffer::<image::Rgb<u16>, _>::from_raw(2, 1, vec![0, 0, 0, 129, 65535, 65535])
            .unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    pixels.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let expected = image::DynamicImage::ImageRgb16(pixels)
        .resize(1, 1, image::imageops::FilterType::Triangle)
        .into_rgba8();
    assert_eq!(
        decode(png.get_ref(), 1),
        Outcome::Ready {
            width: 1,
            height: 1,
            rgba: expected.into_raw(),
        }
    );
}

#[test]
fn viewer_decode_stale_failure_cancellation_refill_and_pool_scheduling() {
    // 1) Decode aspect ratio + corrupt rejection.
    let Outcome::Ready {
        width,
        height,
        rgba,
    } = decode(&encode_png(256, 128), 64)
    else {
        panic!("decode")
    };
    assert_eq!(
        (width, height, rgba.len(), decode(b"bad", 64)),
        (64, 32, 64 * 32 * 4, Outcome::Failed)
    );

    // 2) Stale result dropped after leaving; re-entering delivers; failed render not re-asked.
    let inbox = Inbox::new();
    let step = Step::new(64);
    let (mut v, mut s) = (
        Viewer::new(inbox.later(), |_, _| None),
        ThumbnailStore::new(Settings::default()),
    );
    let t1 = one_req(&mut v, &mut s, 7, 0.0);
    s.sync(
        v.id().unwrap(),
        &ListSource::new(Vec::new()),
        Viewport::new(0..0, Step::new(64)),
    );
    let _ = v.take_requests(&mut s, 0.0);
    assert!(!v.finish(&mut s, (t1, red(64)), 0.0) && s.stats().ready == 0);
    let t2 = one_req(&mut v, &mut s, 7, 1.0);
    assert!(v.finish(&mut s, (t2, red(64)), 1.0) && s.stats().ready == 1);

    let (mut fv, mut fs) = (
        Viewer::new(inbox.later(), |_, _| None),
        ThumbnailStore::new(Settings::default()),
    );
    let tf = one_req(&mut fv, &mut fs, 8, 0.0);
    let fail = made(Err("changed".into()), 64);
    assert!(fail.metadata.is_none() && fv.finish(&mut fs, (tf, fail.outcome), 0.0));
    assert_eq!(
        (fs.stats().failed, fv.take_requests(&mut fs, 1.0).len()),
        (1, 0)
    );

    // 3) fit/clear/Drop cancel only closed/cleared viewers' pending renders.
    let mut main_v = Viewer::new(inbox.later(), |_, _| None);
    let mut overlay = Viewer::new(inbox.later(), |_, _| None);
    let mut cs = ThumbnailStore::new(Settings::default());
    let s32 = Step::new(32);
    main_v.fit(&mut cs, 2);
    overlay.fit(&mut cs, 1);
    cs.sync(
        main_v.id_at(0).unwrap(),
        &photo_at(1),
        Viewport::new(0..1, s32),
    );
    cs.sync(
        main_v.id_at(1).unwrap(),
        &photo_at(3),
        Viewport::new(0..1, s32),
    );
    cs.sync(
        overlay.id().unwrap(),
        &photo_at(2),
        Viewport::new(0..1, s32),
    );
    let mut toks = Vec::new();
    for r in main_v.take_requests(&mut cs, 0.0) {
        let c = Cancellation::default();
        toks.push((r.key, c.clone()));
        main_v.pending.insert(r.ticket, c);
    }
    main_v.fit(&mut cs, 1);
    let _ = main_v.take_requests(&mut cs, 0.0);
    let cancelled = overlay.clear(&mut cs);
    main_v.cancel(&cancelled);
    let tok = |k: u64| {
        toks.iter()
            .find(|(tk, _)| *tk == ThumbKey::new(k))
            .unwrap()
            .1
            .clone()
    };
    assert!(!tok(1).is_cancelled() && tok(2).is_cancelled() && tok(3).is_cancelled());
    drop(main_v);
    assert!(tok(1).is_cancelled());

    // 4) Metadata refill (resync & sync) keeps in-flight renders.
    for use_sync in [false, true] {
        let ids = Ids::default();
        let mut col = Column::new(Location::local("/photos"), false, None);
        col.apply(Edit::Replace(photos(false, &ids)));
        let mut v = Viewer::new(inbox.later(), |_, _| None);
        let mut s = ThumbnailStore::new(Settings::default());
        let _ = v.take_requests(&mut s, 0.0);
        let vid: ViewerId = v.id().unwrap();
        s.sync(vid, &col, Viewport::new(0..3, step).listing(col.version()));
        for r in v.take_requests(&mut s, 0.0) {
            v.pending.insert(r.ticket, Cancellation::default());
        }
        col.apply(Edit::Refill(
            photos(true, &ids).into_iter().enumerate().collect(),
        ));
        if use_sync {
            let _ = s.sync(vid, &col, Viewport::new(0..3, step).listing(col.version()));
        } else {
            let _ = s.resync(vid, &col, col.version());
        }
        assert!(v.take_requests(&mut s, 0.1).is_empty() && v.pending.len() == 3);
    }

    // 5) Pool scheduling matrix.
    use Kind::{Image as I, Pdf as P, RenderedModel as M};
    check_pool(2, &[I, I], 0, &[I], 0, READERS, None);
    check_pool(3, &[P, P], 0, &[P, I], 0, READERS, Some(S::Render(I)));
    check_pool(1, &[], 0, &[P], 0, READERS, Some(S::Render(P)));
    check_pool(4, &[M], 0, &[M, I], 0, READERS, Some(S::Render(I)));
    check_pool(2, &[], 1, &[I], 0, READERS - 1, Some(S::Read));
    check_pool(1, &[I], 0, &[I; 64], 0, 0, None);
    check_pool(2, &[], 0, &[P, I], 1, READERS, Some(S::Render(I)));
    check_pool(2, &[], 2, &[I], 2, READERS - 2, Some(S::Render(I)));
    check_pool(3, &[M], 0, &[I, M, I], 1, READERS, Some(S::Render(I)));
}

#[test]
fn operation_fence_refusal_and_worker_limit_waking() {
    in_own_process(
        "thumbnails::tests::operation_fence_refusal_and_worker_limit_waking",
        &[],
        || {
            for after_end in [false, true] {
                let inbox = Inbox::new();
                let (mut v, mut s) = (
                    Viewer::new(inbox.later(), |_, _| None),
                    ThumbnailStore::new(Settings::default()),
                );
                let key = ThumbKey::new(7);
                let t = one_req(&mut v, &mut s, 7, 0.0);
                let act = file_activity::begin(OperationScope::default());
                let active = (!after_end)
                    .then(|| act.fence([std::path::PathBuf::from("/photos/photo.png")]));
                let res = made(Err(HELD_FOR_OPERATION.to_owned()), 64);
                assert!(v.finish(&mut s, (t, res.outcome), 0.0) && s.stats().failed == 0);
                if after_end {
                    assert_eq!(s.state(key), State::Empty);
                } else {
                    assert!(
                        s.state(key) == State::Stopped && v.take_requests(&mut s, 1.0).is_empty()
                    );
                    drop(active);
                    s.requeue_stopped();
                }
                assert_eq!(v.take_requests(&mut s, 1.0)[0].key, key);
            }

            super::set_worker_limit(1);
            let gate = RenderGate::new();
            gate.submit_images(4);
            assert!(
                gate.drive_until(|| gate.started() == 1 && super::pool_counts() == (0, 0, 3, 1))
            );
            super::set_worker_limit(3);
            assert!(
                gate.drive_until(|| gate.started() == 3 && super::pool_counts() == (0, 0, 1, 3))
            );
            super::set_worker_limit(2);
            assert_eq!(
                (browser::worker_limit(), gate.started(), gate.finished()),
                (2, 3, 0)
            );
            assert!(gate.drain(4));
        },
    );
}

#[test]
fn held_thumbnail_requeues_when_operation_lifts_for_direct_and_symlink_folders() {
    const LIST: Shape = Shape {
        described: "List view",
        list: "list",
        entry: "list-item",
    };
    hosted_in(
        "thumbnails::tests",
        "list",
        "held_thumbnail_requeues_when_operation_lifts_for_direct_and_symlink_folders",
        |mut host| {
            let png = encode_png(48, 32);
            for (sym, name) in [(false, "direct.png"), (true, "linked.png")] {
                let (real, links) = (
                    tempfile::tempdir().expect("d"),
                    tempfile::tempdir().expect("l"),
                );
                let link = links.path().join("media");
                if sym {
                    std::os::unix::fs::symlink(real.path(), &link).expect("sym");
                }
                let shown = if sym { link.as_path() } else { real.path() };
                let rp = real.path().join(name);
                std::fs::write(&rp, &png).expect("w");
                let op = ActiveOperation::begin([]);
                glib::MainContext::default()
                    .block_on(op.release(vec![rp], &gio::Cancellable::new()));

                open(&mut host, LIST, shown);
                let key = {
                    let l = host.app().list.single.pane.listing().expect("l");
                    (0..l.len())
                        .find_map(|i| (l.entry(i).name == name).then(|| l.entry(i).thumbnail))
                        .flatten()
                        .expect("k")
                };
                assert!(
                    host.run_until(PATIENCE, |h| crate::shell::thumbnails(h.app()).state(key)
                        == State::Stopped)
                );
                let (sp, c) = (shown.join(name), png.clone());
                let m = std::fs::metadata(&sp).expect("m").mtime();
                std::thread::spawn(move || thumbnail_cache::store(&sp, m, &c))
                    .join()
                    .expect("store");
                drop(op);
                assert!(host.run_until(PATIENCE, |h| matches!(
                    crate::shell::thumbnails(h.app()).state(key),
                    State::Ready { .. }
                )));
                assert_eq!(crate::shell::thumbnails(host.app()).stats().failed, 0);
            }
        },
    );
}

pub(crate) struct RenderGate {
    state: Arc<(Mutex<(usize, bool)>, Condvar)>,
    finished: Rc<Cell<usize>>,
    _guard: super::TestRenderGuard,
    dir: tempfile::TempDir,
}

impl RenderGate {
    pub(crate) fn new() -> Self {
        let state = Arc::new((Mutex::new((0_usize, false)), Condvar::new()));
        let s = Arc::clone(&state);
        let guard = super::install_test_render(move |_, cancel| {
            let mut g = s.0.lock().unwrap_or_else(|p| p.into_inner());
            g.0 += 1;
            s.1.notify_all();
            while !g.1 && !cancel.is_cancelled() {
                g =
                    s.1.wait_timeout(g, Duration::from_millis(20))
                        .unwrap_or_else(|p| p.into_inner())
                        .0;
            }
            red(16).into()
        });
        Self {
            state,
            finished: Rc::new(Cell::new(0)),
            _guard: guard,
            dir: tempfile::tempdir().expect("dir"),
        }
    }
    pub(crate) fn submit_images(&self, count: usize) {
        for i in 0..count {
            let path = self.dir.path().join(format!("img-{i}.png"));
            std::fs::write(&path, b"not cached").expect("w");
            let fin = Rc::clone(&self.finished);
            super::submit(Job {
                target: Target {
                    source: Source::File(path),
                    kind: Kind::Image,
                },
                edge: 64,
                cancellation: Cancellation::default(),
                done: Box::new(move |_| fin.set(fin.get() + 1)),
            });
        }
    }
    pub(crate) fn started(&self) -> usize {
        self.state.0.lock().unwrap_or_else(|p| p.into_inner()).0
    }
    pub(crate) fn finished(&self) -> usize {
        self.finished.get()
    }
    pub(crate) fn drive_until(&self, pred: impl Fn() -> bool) -> bool {
        let ctx = glib::MainContext::default();
        let deadline = Instant::now() + PATIENCE;
        while Instant::now() < deadline {
            if pred() {
                return true;
            }
            if !ctx.iteration(false) {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        pred()
    }
    pub(crate) fn release(&self) {
        let mut g = self.state.0.lock().unwrap_or_else(|p| p.into_inner());
        g.1 = true;
        self.state.1.notify_all();
    }
    pub(crate) fn drain(&self, expected: usize) -> bool {
        self.release();
        self.drive_until(|| self.finished() == expected && super::pool_counts() == (0, 0, 0, 0))
    }
}
impl Drop for RenderGate {
    fn drop(&mut self) {
        self.release();
    }
}

fn keeps_a_growing_images_thumbnail(mode: &'static str, name: &str) {
    hosted_in("thumbnails::tests", mode, name, |mut host| {
        // The first render is 16 pixels wide; later ones are 8, and wait while `held`.
        let state = Arc::new(Mutex::new((0_u32, false)));
        let rendering = Arc::clone(&state);
        let _guard = super::install_test_render(move |_, cancel| {
            let first = {
                let mut state = rendering.lock().unwrap();
                state.0 += 1;
                state.0 == 1
            };
            while rendering.lock().unwrap().1 && !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(1));
            }
            red(if first { 16 } else { 8 }).into()
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("photo.png");
        std::fs::write(&file, b"start").unwrap();
        let location = Location::local(&file);
        host.app().open(Location::local(dir.path()));

        let shown = |app: &crate::App| {
            let id = crate::shell::known_id(app, &location)?;
            let key = match mode {
                "columns" => app.columns.thumbnail_of(id),
                _ => app.icons.single.pane.thumbnail_of(id),
            }?;
            Some((key, crate::shell::thumbnails(app).state(key)))
        };
        let width = |app: &crate::App| match shown(app) {
            Some((_, State::Ready { width, .. })) => Some(width),
            _ => None,
        };
        assert!(host.run_until(PATIENCE, |h| width(h.app()) == Some(16)));

        let before = shown(host.app()).map(|(key, _)| key);
        state.lock().unwrap().1 = true;
        std::fs::write(&file, b"start and more").unwrap();
        assert!(host.run_until(PATIENCE, |h| {
            shown(h.app()).map(|(key, _)| key) != before && state.lock().unwrap().0 > 1
        }));
        assert_eq!(
            width(host.app()),
            Some(16),
            "lost its thumbnail while the new one rendered"
        );
        state.lock().unwrap().1 = false;
        assert!(host.run_until(PATIENCE, |h| width(h.app()) == Some(8)));
    });
}

#[test]
fn a_growing_image_keeps_its_thumbnail_in_icons() {
    keeps_a_growing_images_thumbnail("icons", "a_growing_image_keeps_its_thumbnail_in_icons");
}

#[test]
fn a_growing_image_keeps_its_thumbnail_in_columns() {
    keeps_a_growing_images_thumbnail("columns", "a_growing_image_keeps_its_thumbnail_in_columns");
}

fn hidden_views_release_and_restore_their_thumbnails(mode: &'static str, name: &str) {
    hosted_in("thumbnails::tests", mode, name, |mut host| {
        let _guard = super::install_test_render(|_, _| red(16).into());
        let (photos, plain) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for i in 0..3 {
            std::fs::write(photos.path().join(format!("{i}.png")), b"photo").unwrap();
            std::fs::write(plain.path().join(format!("{i}.txt")), b"text").unwrap();
        }
        let pinned = |app: &crate::App| crate::shell::thumbnails(app).stats().protected_bytes;
        let all = 3 * 16 * 16 * 4;
        host.app().open(Location::local(photos.path()));
        assert!(host.run_until(PATIENCE, |h| pinned(h.app()) == all));

        let first = crate::shell::tabs::shown_tab(host.app());
        host.runtime().update(|app, tx| {
            crate::shell::tabs::open(app, Some(Location::local(plain.path())), 1, tx);
        });
        assert!(
            host.run_until(PATIENCE, |h| pinned(h.app()) == 0),
            "a hidden tab kept its thumbnails pinned"
        );
        host.runtime().update(|app, tx| {
            crate::shell::tabs::show(app, first, tx);
        });
        assert!(
            host.run_until(PATIENCE, |h| pinned(h.app()) == all),
            "the tab shown again did not ask for its thumbnails"
        );

        let other = if mode == "list" { "icons" } else { "list" };
        for shown in [other, mode, other] {
            host.runtime().update(|app, tx| {
                assert!(crate::shell::show_view(app, shown, tx));
            });
            assert!(
                host.run_until(PATIENCE, |h| pinned(h.app()) == all),
                "{shown} did not ask for its thumbnails"
            );
        }
        host.app().open(Location::local(plain.path()));
        assert!(
            host.run_until(PATIENCE, |h| pinned(h.app()) == 0),
            "the view switched away from kept its thumbnails pinned"
        );
    });
}

#[test]
fn hidden_list_views_release_and_restore_their_thumbnails() {
    hidden_views_release_and_restore_their_thumbnails(
        "list",
        "hidden_list_views_release_and_restore_their_thumbnails",
    );
}

#[test]
fn hidden_icons_views_release_and_restore_their_thumbnails() {
    hidden_views_release_and_restore_their_thumbnails(
        "icons",
        "hidden_icons_views_release_and_restore_their_thumbnails",
    );
}

#[test]
fn hidden_columns_views_release_and_restore_their_thumbnails() {
    hidden_views_release_and_restore_their_thumbnails(
        "columns",
        "hidden_columns_views_release_and_restore_their_thumbnails",
    );
}

#[test]
fn starting_a_thumbnail_read_wakes_the_glib_loop_without_a_pump() {
    let cache = tempfile::tempdir().expect("cache");
    in_own_process(
        "thumbnails::tests::starting_a_thumbnail_read_wakes_the_glib_loop_without_a_pump",
        &[("XDG_CACHE_HOME", cache.path().as_os_str())],
        || {
            let dir = tempfile::tempdir().expect("dir");
            let file = dir.path().join("photo.png");
            let png = encode_png(48, 32);
            std::fs::write(&file, &png).expect("write");
            let mtime = std::fs::metadata(&file).expect("meta").mtime();
            thumbnail_cache::store(&file, mtime, &png);

            let ctx = glib::MainContext::default();
            let _owner = ctx.acquire().expect("the default main context");
            let (notify, notified) = mpsc::channel();
            let glib = GlibLoop::start(ctx.clone(), move || {
                let _ = notify.send(());
            })
            .expect("GLib waiter");
            let budget = Duration::from_millis(8);
            let deadline = Instant::now() + PATIENCE;
            glib.pump(budget);
            while notified.recv_timeout(Duration::from_millis(50)).is_ok() {
                assert!(Instant::now() < deadline, "the context never went idle");
                glib.pump(budget);
            }

            let outcome = Rc::new(Cell::new(None));
            let made = Rc::clone(&outcome);
            super::submit(Job {
                target: Target {
                    source: Source::File(file),
                    kind: Kind::Image,
                },
                edge: 64,
                cancellation: Cancellation::default(),
                done: Box::new(move |result| {
                    made.set(Some(matches!(result.outcome, Outcome::Ready { .. })));
                }),
            });
            assert!(
                notified.recv_timeout(Duration::from_secs(2)).is_ok(),
                "starting a read left the GLib wait stale"
            );

            while outcome.get().is_none() {
                assert!(Instant::now() < deadline, "the read never finished");
                glib.pump(budget);
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(outcome.get(), Some(true), "expected a cached thumbnail");
        },
    );
}

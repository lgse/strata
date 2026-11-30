// SPDX-License-Identifier: MIT

use strata_components::{
    contract::{EntryId, EntryKind, ListEntry, ListSource, ThumbKey},
    thumbnails::{Outcome, Settings, Step, ThumbnailStore, ViewerId, Viewport},
};
use strata_preview::sandbox::Cancellation;

use super::{Job, Kind, Pool, Queued, READERS, Source, Start, Target, Viewer, decode, made};
use crate::slots::Inbox;

mod non_native;

fn photo() -> ListSource {
    let mut entry = ListEntry::new(EntryId::new(1), "photo.png", EntryKind::File, "");
    entry.thumbnail = Some(ThumbKey::new(7));
    ListSource::new(vec![entry])
}

fn red(width: u32) -> Outcome {
    Outcome::Ready {
        width,
        height: width,
        rgba: [255, 0, 0, 255].repeat((width * width) as usize),
    }
}

#[test]
fn a_result_for_a_folder_left_is_dropped_without_touching_the_store() {
    let inbox = Inbox::new();
    let mut viewer = Viewer::new(inbox.later(), |_, _| None);
    let mut store = ThumbnailStore::new(Settings::default());
    let shown = photo();
    let step = Step::new(64);
    let requests = viewer.take_requests(&mut store, 0.0);
    assert!(requests.is_empty(), "nothing is shown yet");
    let id = viewer.id().expect("a viewer");
    store.sync(id, &shown, Viewport::new(0..1, step));
    let ticket = viewer.take_requests(&mut store, 0.0)[0].ticket;
    viewer.pending.insert(ticket, Cancellation::default());

    store.sync(id, &ListSource::new(Vec::new()), Viewport::new(0..0, step));
    let _ = viewer.take_requests(&mut store, 0.0);

    assert!(!viewer.finish(&mut store, (ticket, red(64)), 0.0));
    assert_eq!(store.stats().ready, 0);

    store.sync(id, &shown, Viewport::new(0..1, step));
    let ticket = viewer.take_requests(&mut store, 1.0)[0].ticket;
    viewer.pending.insert(ticket, Cancellation::default());
    assert!(viewer.finish(&mut store, (ticket, red(64)), 1.0));
    assert_eq!(store.stats().ready, 1);
}

/// A render larger than the step is scaled down to it, keeping its shape.
#[test]
fn a_render_is_decoded_down_to_its_step() {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(256, 128, image::Rgba([0, 255, 0, 255]));
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("a PNG");

    let Outcome::Ready {
        width,
        height,
        rgba,
    } = decode(&png, 64)
    else {
        panic!("not decoded");
    };
    assert_eq!((width, height), (64, 32));
    assert_eq!(rgba.len(), 64 * 32 * 4);
    assert_eq!(decode(b"not a png", 64), Outcome::Failed);
}

#[test]
fn a_failed_render_leaves_the_icon_and_is_not_asked_again() {
    let inbox = Inbox::new();
    let mut viewer = Viewer::new(inbox.later(), |_, _| None);
    let mut store = ThumbnailStore::new(Settings::default());
    let _ = viewer.take_requests(&mut store, 0.0);
    let id = viewer.id().expect("a viewer");
    store.sync(id, &photo(), Viewport::new(0..1, Step::new(64)));
    let ticket = viewer.take_requests(&mut store, 0.0)[0].ticket;
    viewer.pending.insert(ticket, Cancellation::default());

    let made = made(Err("Browser input changed while rendering".into()), 64);
    assert!(made.metadata.is_none());
    let outcome = made.outcome;
    assert_eq!(outcome, Outcome::Failed);
    assert!(viewer.finish(&mut store, (ticket, outcome), 0.0));

    let stats = store.stats();
    assert_eq!((stats.ready, stats.failed), (0, 1));
    assert!(viewer.take_requests(&mut store, 1.0).is_empty());
}

fn queued(kind: Kind) -> Queued {
    let source = match kind {
        Kind::Camera => Source::Camera("gphoto2://camera/DCIM/IMG_0001.JPG".into()),
        _ => Source::File("file".into()),
    };
    Queued {
        job: Job {
            target: Target { source, kind },
            edge: 64,
            cancellation: Cancellation::default(),
            done: Box::new(|_| {}),
        },
        modified: None,
    }
}

/// What the pool starts next.
#[derive(Debug, PartialEq)]
enum Started {
    Read,
    Render(Kind),
}

struct Case {
    name: &'static str,
    limit: usize,
    /// Renders running.
    running: Vec<Kind>,
    /// Cache reads running, and waiting.
    reading: usize,
    reads: usize,
    /// Renders waiting, in order, the first `cancelled` of them abandoned.
    renders: Vec<Kind>,
    cancelled: usize,
    room: usize,
    starts: Option<Started>,
}

impl Case {
    /// A pool with nothing running or waiting.
    fn idle(name: &'static str, limit: usize, room: usize, starts: Option<Started>) -> Self {
        Self {
            name,
            limit,
            running: vec![],
            reading: 0,
            reads: 0,
            renders: vec![],
            cancelled: 0,
            room,
            starts,
        }
    }
}

fn pool_cases() -> Vec<Case> {
    use Kind::{Image, Pdf};
    let render = |kind| Some(Started::Render(kind));
    vec![
        Case {
            running: vec![Image, Image],
            renders: vec![Image],
            ..Case::idle("every render slot busy", 2, READERS, None)
        },
        Case {
            running: vec![Image],
            renders: vec![Image],
            ..Case::idle("a free render slot", 2, READERS, render(Image))
        },
        Case {
            running: vec![Pdf, Pdf],
            renders: vec![Pdf, Image],
            ..Case::idle(
                "a slot kept from the heavy kinds",
                3,
                READERS,
                render(Image),
            )
        },
        Case {
            renders: vec![Pdf],
            ..Case::idle("one worker takes a heavy kind", 1, READERS, render(Pdf))
        },
    ]
}

fn queue_cases() -> Vec<Case> {
    use Kind::{Image, Pdf, RenderedModel};
    let render = |kind| Some(Started::Render(kind));
    vec![
        Case {
            running: vec![RenderedModel],
            renders: vec![RenderedModel, Image],
            ..Case::idle("one STL at a time", 4, READERS, render(Image))
        },
        Case {
            running: vec![Image],
            reads: 1,
            renders: vec![Image],
            ..Case::idle(
                "a cache read, every render slot busy",
                1,
                READERS - 1,
                Some(Started::Read),
            )
        },
        Case {
            reads: 1,
            renders: vec![Image],
            ..Case::idle(
                "a cache read before a render",
                2,
                READERS - 1,
                Some(Started::Read),
            )
        },
        Case {
            reading: READERS,
            reads: 1,
            ..Case::idle("every reader busy", 2, 0, None)
        },
        Case {
            running: vec![Image],
            renders: vec![Image; 64],
            ..Case::idle("the queue full", 1, 0, None)
        },
        Case {
            renders: vec![Pdf, Image],
            cancelled: 1,
            ..Case::idle(
                "a cancelled waiting render never reaches a worker",
                2,
                READERS,
                render(Image),
            )
        },
    ]
}

#[test]
fn the_pool_starts_what_its_limits_allow() {
    for case in pool_cases().into_iter().chain(queue_cases()) {
        let mut pool = Pool::default();
        for kind in &case.running {
            pool.count(*kind, true);
        }
        pool.reading = case.reading;
        pool.reads
            .extend((0..case.reads).map(|_| queued(Kind::Image)));
        pool.renders
            .extend(case.renders.iter().map(|kind| queued(*kind)));
        for queued in pool.renders.iter().take(case.cancelled) {
            queued.job.cancellation.cancel();
        }

        assert_eq!(pool.room(case.limit), case.room, "{}: room", case.name);
        let started = pool.next(case.limit).map(|start| match start {
            Start::Read(_) => Started::Read,
            Start::Render(queued) => Started::Render(queued.job.target.kind),
        });
        assert_eq!(started, case.starts, "{}", case.name);
    }
}

fn photo_at(index: u64) -> ListSource {
    let mut entry = ListEntry::new(EntryId::new(index), "photo.png", EntryKind::File, "");
    entry.thumbnail = Some(ThumbKey::new(index));
    ListSource::new(vec![entry])
}

#[test]
fn a_viewer_fitted_to_fewer_parts_leaves_none_behind() {
    let inbox = Inbox::new();
    let mut viewer = Viewer::new(inbox.later(), |_, _| None);
    let mut store = ThumbnailStore::new(Settings::default());
    let step = Step::new(32);
    for round in 0..20 {
        viewer.fit(&mut store, 3);
        for part in 0..3 {
            let id = viewer.id_at(part).expect("a viewer for each part");
            store.sync(id, &photo_at(part as u64 + 1), Viewport::new(0..1, step));
        }
        for request in viewer.take_requests(&mut store, f64::from(round)) {
            viewer
                .pending
                .insert(request.ticket, Cancellation::default());
        }
        assert_eq!(viewer.pending.len(), 3, "round {round}: one request a part");

        viewer.fit(&mut store, 1);
        let _ = viewer.take_requests(&mut store, f64::from(round));
        assert_eq!(viewer.id_at(1), None, "round {round}");
        assert_eq!(
            viewer.pending.len(),
            1,
            "round {round}: the closed parts' cancelled"
        );
        assert_eq!(store.stats().requested, 1, "round {round}");
        viewer.pending.clear();
        store.sync(
            viewer.id_at(0).expect("the first part"),
            &ListSource::new(Vec::new()),
            Viewport::new(0..0, step),
        );
        let _ = viewer.take_requests(&mut store, f64::from(round));
    }
}

#[test]
fn clearing_one_viewer_cancels_only_its_unique_requests() {
    let inbox = Inbox::new();
    let mut main_view = Viewer::new(inbox.later(), |_, _| None);
    let mut overlay = Viewer::new(inbox.later(), |_, _| None);
    let mut store = ThumbnailStore::new(Settings::default());
    let step = Step::new(32);

    main_view.fit(&mut store, 1);
    overlay.fit(&mut store, 1);
    store.sync(
        main_view.id().expect("main viewer"),
        &photo_at(1),
        Viewport::new(0..1, step),
    );
    store.sync(
        overlay.id().expect("overlay viewer"),
        &photo_at(2),
        Viewport::new(0..1, step),
    );
    let mut tokens = Vec::new();
    for request in main_view.take_requests(&mut store, 0.0) {
        let cancel = Cancellation::default();
        tokens.push((request.key, cancel.clone()));
        main_view.pending.insert(request.ticket, cancel);
    }
    assert_eq!(tokens.len(), 2, "both viewers' thumbnails requested");

    // Clearing the overlay viewer cancels only key 2, even though main_view pumped both.
    let cancelled = overlay.clear(&mut store);
    main_view.cancel(&cancelled);
    assert_eq!(overlay.id(), None, "overlay viewer registration dropped");
    assert_eq!(store.stats().requested, 1, "main viewer request remains");
    assert!(
        !tokens
            .iter()
            .find(|(k, _)| *k == ThumbKey::new(1))
            .unwrap()
            .1
            .is_cancelled(),
        "main viewer request stays active"
    );
    assert!(
        tokens
            .iter()
            .find(|(k, _)| *k == ThumbKey::new(2))
            .unwrap()
            .1
            .is_cancelled(),
        "overlay viewer request was cancelled immediately"
    );
}

#[test]
fn dropping_viewer_cancels_remaining_pending_jobs() {
    let inbox = Inbox::new();
    let mut viewer = Viewer::new(inbox.later(), |_, _| None);
    let mut store = ThumbnailStore::new(Settings::default());
    let step = Step::new(32);

    viewer.fit(&mut store, 1);
    store.sync(
        viewer.id().expect("viewer"),
        &photo_at(1),
        Viewport::new(0..1, step),
    );
    let request = viewer.take_requests(&mut store, 0.0)[0];
    let cancellation = Cancellation::default();
    viewer.pending.insert(request.ticket, cancellation.clone());
    assert!(!cancellation.is_cancelled());

    drop(viewer);
    assert!(
        cancellation.is_cancelled(),
        "dropping Viewer cancels all remaining in-flight thumbnail jobs"
    );
}

fn photos(filled: bool, ids: &crate::slots::Ids) -> Vec<crate::listing::Row> {
    use strata_core::model::{EntryKind as Kind, FileEntry, Location, MetadataValue};
    (0..3)
        .map(|index| {
            let name = format!("photo-{index}.png");
            let (modified, size) = match filled {
                true => (MetadataValue::Known(1), MetadataValue::Known(10)),
                false => (MetadataValue::Unknown, MetadataValue::Unknown),
            };
            let entry = FileEntry {
                location: Location::local(format!("/photos/{name}")),
                thumbnail_path: None,
                native_name: name.clone().into(),
                display_name: name,
                kind: Kind::File,
                size,
                modified_unix_seconds: modified,
                created_unix_seconds: MetadataValue::Unknown,
                recent_unix_seconds: MetadataValue::Unknown,
                recent_uri: None,
                mode: MetadataValue::Unknown,
                image_dimensions: MetadataValue::Unknown,
                child_count: MetadataValue::Unknown,
                duration_seconds: MetadataValue::Unknown,
                listable: MetadataValue::Unavailable,
                is_hidden: false,
            };
            crate::listing::Row::of(&entry, ids)
        })
        .collect()
}

/// How a view tells the store its listing changed after a fill.
type Retell = fn(&mut ThumbnailStore, ViewerId, &crate::listing::Column);

#[test]
fn a_fill_landing_after_the_first_poll_asks_nothing_again() {
    use crate::listing::{Column, Edit};
    use strata_core::model::Location;
    let retells: [(&str, Retell); 2] = [
        ("resync, as Columns' poll does", |store, id, column| {
            let _ = store.resync(id, column, column.version());
        }),
        (
            "sync again, as a view's on_visible does",
            |store, id, column| {
                let view = Viewport::new(0..3, Step::new(64)).listing(column.version());
                let _ = store.sync(id, column, view);
            },
        ),
    ];
    for (how, retell) in retells {
        let ids = crate::slots::Ids::default();
        let mut column = Column::new(Location::local("/photos"), false, None);
        column.apply(Edit::Replace(photos(false, &ids)));
        let inbox = Inbox::new();
        let mut viewer = Viewer::new(inbox.later(), |_, _| None);
        let mut store = ThumbnailStore::new(Settings::default());
        let _ = viewer.take_requests(&mut store, 0.0);
        let id = viewer.id().expect("a viewer");
        let view = Viewport::new(0..3, Step::new(64)).listing(column.version());
        store.sync(id, &column, view);
        for request in viewer.take_requests(&mut store, 0.0) {
            viewer
                .pending
                .insert(request.ticket, Cancellation::default());
        }
        assert_eq!(viewer.pending.len(), 3, "{how}: one request a photo");

        let filled = photos(true, &ids).into_iter().enumerate().collect();
        column.apply(Edit::Refill(filled));
        retell(&mut store, id, &column);

        assert!(
            viewer.take_requests(&mut store, 0.1).is_empty(),
            "{how}: asked again"
        );
        assert_eq!(viewer.pending.len(), 3, "{how}: a request cancelled");
    }
}

#[test]
fn a_report_of_no_rows_in_a_listed_folder_cancels_no_render() {
    use crate::{
        columns::thumbs::Synced,
        listing::{Column, Edit},
    };
    use strata_components::contract::EntrySource;
    use strata_core::model::Location;
    let ids = crate::slots::Ids::default();
    let mut column = Column::new(Location::local("/photos"), false, None);
    column.apply(Edit::Replace(photos(true, &ids)));
    let inbox = Inbox::new();
    let mut viewer = Viewer::new(inbox.later(), |_, _| None);
    let mut store = ThumbnailStore::new(Settings::default());
    let _ = viewer.take_requests(&mut store, 0.0);
    let id = viewer.id().expect("a viewer");
    let mut synced = Synced::default();
    let poll = |synced: &mut Synced, store: &mut ThumbnailStore, range| {
        synced.range = Some(range);
        let version = column.version();
        let sync = synced.next(column.location(), version, column.len(), false);
        let _ = sync.tell(store, id, &column, version, Step::new(64));
    };
    poll(&mut synced, &mut store, 0..3);
    for request in viewer.take_requests(&mut store, 0.0) {
        viewer
            .pending
            .insert(request.ticket, Cancellation::default());
    }
    assert_eq!(viewer.pending.len(), 3, "one request a photo");

    poll(&mut synced, &mut store, 0..0);

    assert!(viewer.take_requests(&mut store, 0.1).is_empty());
    assert_eq!(viewer.pending.len(), 3, "every request still out");
}

fn assert_operation_refusal(row: &str, refused_after_end: bool) {
    use strata_components::thumbnails::State;
    use strata_core::file_activity::{self, HELD_FOR_OPERATION, OperationScope};

    let inbox = Inbox::new();
    let mut viewer = Viewer::new(inbox.later(), |_, _| None);
    let mut store = ThumbnailStore::new(Settings::default());
    let _ = viewer.take_requests(&mut store, 0.0);
    let id = viewer.id().expect("a viewer");
    let key = ThumbKey::new(7);
    store.sync(id, &photo(), Viewport::new(0..1, Step::new(64)));
    let ticket = viewer.take_requests(&mut store, 0.0)[0].ticket;
    viewer.pending.insert(ticket, Cancellation::default());

    let activity = file_activity::begin(OperationScope::default());
    let fence = activity.fence([std::path::PathBuf::from("/photos/photo.png")]);
    let active_fence = (!refused_after_end).then_some(fence);

    let made = made(Err(HELD_FOR_OPERATION.to_owned()), 64);
    assert!(made.metadata.is_none(), "{row}");
    assert_eq!(made.outcome, Outcome::Stopped, "{row}");
    assert!(viewer.finish(&mut store, (ticket, made.outcome), 0.0));

    let stats = store.stats();
    assert_eq!(
        stats.failed, 0,
        "{row}: refusal must not enter failure cache"
    );
    if refused_after_end {
        assert_eq!(
            (stats.stopped, store.state(key)),
            (0, State::Empty),
            "{row}"
        );
    } else {
        assert_eq!(
            (stats.stopped, store.state(key)),
            (1, State::Stopped),
            "{row}"
        );
        assert!(viewer.take_requests(&mut store, 1.0).is_empty(), "{row}");
        drop(active_fence);
        store.requeue_stopped();
    }
    let retried = viewer.take_requests(&mut store, 1.0);
    assert_eq!(retried.len(), 1, "{row}: retried without waiting 30 s");
    assert_eq!(retried[0].key, key, "{row}");
}

#[test]
fn a_thumbnail_released_by_an_operation_is_not_remembered_as_failed() {
    crate::test_support::in_own_process(
        "thumbnails::tests::a_thumbnail_released_by_an_operation_is_not_remembered_as_failed",
        &[],
        || {
            for (row, refused_after_end) in [
                ("refused while a fence is active", false),
                ("refused after the fence already lifted", true),
            ] {
                assert_operation_refusal(row, refused_after_end);
            }
        },
    );
}

fn encode_png() -> Vec<u8> {
    let mut png = Vec::new();
    let image = image::RgbaImage::from_pixel(48, 32, image::Rgba([40, 160, 210, 255]));
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode png");
    png
}

fn assert_held_thumbnail_recovers(
    host: &mut crate::host::offscreen::Offscreen,
    row: &str,
    use_symlink: bool,
    name: &str,
    png: &[u8],
) {
    use std::os::unix::fs::MetadataExt;
    use strata_components::{contract::EntrySource, thumbnails::State};
    use strata_fs::adapters::{ActiveOperation, thumbnail_cache};

    use crate::test_support::{
        PATIENCE,
        view::{Shape, open},
    };

    const LIST: Shape = Shape {
        described: "List view",
        list: "list",
        entry: "list-item",
    };

    let real_folder = tempfile::tempdir().expect("folder");
    let links = tempfile::tempdir().expect("link folder");
    let link = links.path().join("media");
    if use_symlink {
        std::os::unix::fs::symlink(real_folder.path(), &link).expect("linked folder");
    }
    let shown_in = if use_symlink {
        link.as_path()
    } else {
        real_folder.path()
    };
    let real_path = real_folder.path().join(name);
    std::fs::write(&real_path, png).expect("write png");

    let operation = ActiveOperation::begin([]);
    glib::MainContext::default()
        .block_on(operation.release(vec![real_path.clone()], &gio::Cancellable::new()));

    open(host, LIST, shown_in);
    let key = {
        let listing = host.app().list.single.pane.listing().expect("folder shown");
        let index = (0..listing.len())
            .find(|index| listing.entry(*index).name == name)
            .expect("the image's row");
        listing.entry(index).thumbnail.expect("a thumbnail key")
    };

    let stopped = host.run_until(PATIENCE, |host| {
        crate::shell::thumbnails(host.app()).state(key) == State::Stopped
    });
    let stats = crate::shell::thumbnails(host.app()).stats();
    assert!(stopped, "{row}: expected State::Stopped while fenced");
    assert_eq!(stats.failed, 0, "{row}: must not cache failure");

    // Seed the disk cache off the UI thread only after the fenced render returned
    // HELD_FOR_OPERATION, so the retry decodes deterministically without bwrap.
    let shown_path = shown_in.join(name);
    let mtime = std::fs::metadata(&shown_path).expect("metadata").mtime();
    let cached = png.to_vec();
    std::thread::spawn(move || thumbnail_cache::store(&shown_path, mtime, &cached))
        .join()
        .expect("store cached thumbnail");

    drop(operation);

    let ready = host.run_until(PATIENCE, |host| {
        matches!(
            crate::shell::thumbnails(host.app()).state(key),
            State::Ready { .. }
        )
    });
    let stats = crate::shell::thumbnails(host.app()).stats();
    assert!(ready, "{row}: expected State::Ready after Notice::Lifted");
    assert_eq!((stats.failed, stats.stopped), (0, 0), "{row}");
}

#[test]
fn a_held_thumbnail_requeues_and_renders_when_its_operation_lifts() {
    crate::test_support::view::hosted_in(
        "thumbnails::tests",
        "list",
        "a_held_thumbnail_requeues_and_renders_when_its_operation_lifts",
        |mut host| {
            let png = encode_png();
            for (row, use_symlink, name) in [
                ("direct folder", false, "direct.png"),
                ("symlinked folder", true, "linked.png"),
            ] {
                assert_held_thumbnail_recovers(&mut host, row, use_symlink, name, &png);
            }
        },
    );
}

pub(crate) struct RenderGate {
    state: std::sync::Arc<(std::sync::Mutex<(usize, bool)>, std::sync::Condvar)>,
    finished: std::rc::Rc<std::cell::Cell<usize>>,
    _guard: super::TestRenderGuard,
    dir: tempfile::TempDir,
}

impl RenderGate {
    pub(crate) fn new() -> Self {
        let state = std::sync::Arc::new((
            std::sync::Mutex::new((0_usize, false)),
            std::sync::Condvar::new(),
        ));
        let hook_state = std::sync::Arc::clone(&state);
        let guard = super::install_test_render(move |_path, cancellation| {
            let (lock, changed) = &*hook_state;
            let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
            guard.0 += 1;
            changed.notify_all();
            while !guard.1 && !cancellation.is_cancelled() {
                guard = changed
                    .wait_timeout(guard, std::time::Duration::from_millis(20))
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
            }
            red(16).into()
        });
        Self {
            state,
            finished: std::rc::Rc::new(std::cell::Cell::new(0)),
            _guard: guard,
            dir: tempfile::tempdir().expect("temp dir for thumbnail jobs"),
        }
    }

    pub(crate) fn submit_images(&self, count: usize) {
        for index in 0..count {
            let path = self.dir.path().join(format!("img-{index}.png"));
            std::fs::write(&path, b"not cached").expect("write dummy png");
            let finished = std::rc::Rc::clone(&self.finished);
            super::submit(Job {
                target: Target {
                    source: Source::File(path),
                    kind: Kind::Image,
                },
                edge: 64,
                cancellation: Cancellation::default(),
                done: Box::new(move |_| finished.set(finished.get() + 1)),
            });
        }
    }

    pub(crate) fn started(&self) -> usize {
        self.state.0.lock().unwrap_or_else(|p| p.into_inner()).0
    }

    pub(crate) fn finished(&self) -> usize {
        self.finished.get()
    }

    pub(crate) fn drive_until(&self, predicate: impl Fn() -> bool) -> bool {
        let context = glib::MainContext::default();
        let deadline = std::time::Instant::now() + crate::test_support::PATIENCE;
        while std::time::Instant::now() < deadline {
            if predicate() {
                return true;
            }
            if !context.iteration(false) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        predicate()
    }

    pub(crate) fn release(&self) {
        let (lock, changed) = &*self.state;
        let mut guard = lock.lock().unwrap_or_else(|p| p.into_inner());
        guard.1 = true;
        changed.notify_all();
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

#[test]
fn raising_worker_limit_wakes_queued_renders_without_waiting_for_active_job() {
    use strata_preview::sandbox::browser;

    crate::test_support::in_own_process(
        "thumbnails::tests::raising_worker_limit_wakes_queued_renders_without_waiting_for_active_job",
        &[],
        || {
            super::set_worker_limit(1);
            assert_eq!(browser::worker_limit(), 1);

            let gate = RenderGate::new();
            gate.submit_images(4);

            assert!(
                gate.drive_until(|| gate.started() == 1 && super::pool_counts() == (0, 0, 3, 1)),
                "one render running and three queued at limit 1; started={}, pool={:?}",
                gate.started(),
                super::pool_counts()
            );
            assert_eq!(gate.finished(), 0, "first render remains blocked");

            // Raising the limit must immediately wake waiting renders up to the new limit
            // without waiting for the blocked active render to finish.
            super::set_worker_limit(3);
            assert_eq!(browser::worker_limit(), 3);
            assert!(
                gate.drive_until(|| gate.started() == 3 && super::pool_counts() == (0, 0, 1, 3)),
                "queued renders wake immediately up to new limit 3; started={}, pool={:?}",
                gate.started(),
                super::pool_counts()
            );
            assert_eq!(
                gate.finished(),
                0,
                "queued renders woke while the first render was still blocked"
            );

            // Lowering the limit below active count does not start the 4th queued job.
            super::set_worker_limit(2);
            assert_eq!(browser::worker_limit(), 2);
            assert_eq!(gate.started(), 3);
            assert_eq!(super::pool_counts(), (0, 0, 1, 3));

            assert!(
                gate.drain(4),
                "releasing blocked renders drains all four jobs; finished={}, pool={:?}",
                gate.finished(),
                super::pool_counts()
            );
        },
    );
}

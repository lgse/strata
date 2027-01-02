// SPDX-License-Identifier: MIT

use std::{
    cell::RefCell,
    collections::VecDeque,
    hash::{BuildHasher, Hasher, RandomState},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use gio::prelude::FileExt;
use strata_components::{contract::ThumbKey, thumbnails::Outcome};
use strata_core::{file_activity, model::FileEntry};
use strata_fs::adapters::thumbnail_cache;
use strata_preview::{
    sandbox::{
        Cancellation,
        browser::{self, Thumbnail},
        metadata::MediaMetadata,
    },
    services::camera_preview,
};

mod camera;
mod kind;
mod persist;
mod viewer;
mod volumes;

use kind::Kind;

use crate::listing::known;
pub(crate) use viewer::{
    Viewer, drain_cancelled, drop_all_views, drop_nonshown, drop_viewer, watch_operations,
};
pub(crate) use volumes::watch as watch_volumes;

/// How a file's thumbnail is produced, if it can have one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Source {
    /// A local path: native file, physical Trash file, or GVfs FUSE mirror.
    File(PathBuf),
    /// A camera or MTP URI whose thumbnail is fetched through GIO's `preview::icon`.
    Camera(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Target {
    pub(crate) source: Source,
    pub(crate) kind: Kind,
}

pub(crate) fn target(entry: &FileEntry) -> Option<Target> {
    resolve_target(entry, remote_mirror_path)
}

fn remote_mirror_path(uri: &str) -> Option<PathBuf> {
    gio::File::for_uri(uri).path()
}

fn resolve_target(
    entry: &FileEntry,
    mirror: impl FnOnce(&str) -> Option<PathBuf>,
) -> Option<Target> {
    // Directories never get thumbnails, and a thumbnail of a root-only file
    // would persist in the user's shared cache.
    if entry.is_directory() || entry.location.is_administrator() {
        return None;
    }
    if let Some(path) = entry.local_thumbnail_path() {
        let name = entry
            .location
            .native_path()
            .unwrap_or_else(|| Path::new(&entry.display_name));
        let kind = kind::of(name)?;
        return Some(Target {
            source: Source::File(path.to_path_buf()),
            kind,
        });
    }
    remote_target(entry, mirror)
}

fn remote_target(
    entry: &FileEntry,
    mirror: impl FnOnce(&str) -> Option<PathBuf>,
) -> Option<Target> {
    let uri = entry.location.uri_value()?;
    let backend = entry.location.backend_name();
    if backend == "gphoto2" {
        let supported =
            kind::of(Path::new(&entry.native_name)).is_some_and(|kind| !kind.local_only());
        return supported.then(|| Target {
            source: Source::Camera(uri.to_owned()),
            kind: Kind::Camera,
        });
    }
    // Trash entries without a validated local `thumbnail_path` stay on their fallback icon.
    if backend == "trash" {
        return None;
    }
    // GVfs FUSE paths are render inputs only; navigation retains the URI identity.
    let kind = kind::of(Path::new(&entry.display_name))?;
    if kind.local_only() {
        return None;
    }
    if let Some(path) = mirror(uri) {
        return Some(Target {
            source: Source::File(path),
            kind,
        });
    }
    (backend == "mtp").then(|| Target {
        source: Source::Camera(uri.to_owned()),
        kind: Kind::Camera,
    })
}

/// Moves the window's thumbnails to the keys a listing's renamed and changed files have now.
pub(crate) fn rekey(
    app: &mut crate::App,
    relocated: Vec<(ThumbKey, ThumbKey)>,
    outdated: Vec<(ThumbKey, ThumbKey)>,
) {
    let store = app.window.thumbnails_mut();
    for (from, to) in relocated {
        store.relocate(from, to);
    }
    for (from, to) in outdated {
        store.supersede(from, to);
    }
}

pub(crate) fn classify(entry: &FileEntry) -> (Option<ThumbKey>, bool) {
    classify_with(entry, remote_mirror_path)
}

/// Already-cached in-memory thumbnail for `entry` and its pixel dimensions, without queueing work.
pub(crate) fn cached(app: &crate::App, entry: &FileEntry) -> Option<(rune::Pixels, [u32; 2])> {
    let store = crate::shell::thumbnails(app);
    // Listings keep a row's initial `ThumbKey` across metadata refills (`Row::keep_key_of`),
    // so check active views' rows before falling back to recomputing the key from `entry`.
    if let Some(id) = crate::shell::known_id(app, &entry.location) {
        let view_keys = [
            app.filter.pane.thumbnail_of(id),
            app.columns.thumbnail_of(id),
            app.list.single.pane.thumbnail_of(id),
            app.icons.single.pane.thumbnail_of(id),
        ];
        for key in view_keys.into_iter().flatten() {
            if let Some(ready) = store.ready_pixels(key) {
                return Some(ready);
            }
        }
    }
    let (key, _) = classify(entry);
    store.ready_pixels(key?)
}

fn classify_with(
    entry: &FileEntry,
    mirror: impl FnOnce(&str) -> Option<PathBuf>,
) -> (Option<ThumbKey>, bool) {
    let Some(target) = resolve_target(entry, mirror) else {
        return (None, false);
    };
    let (tag, identity) = match entry.location.native_path() {
        Some(path) => (0_u8, path.as_os_str().as_encoded_bytes()),
        None => (
            1_u8,
            entry.location.uri_value().unwrap_or_default().as_bytes(),
        ),
    };
    let key = hash_thumb_key(
        tag,
        identity,
        known(&entry.modified_unix_seconds),
        known(&entry.size),
    );
    (Some(ThumbKey::new(key)), target.kind == Kind::RenderedModel)
}

fn thumb_seed() -> u64 {
    static SEED: OnceLock<u64> = OnceLock::new();
    *SEED.get_or_init(|| RandomState::new().build_hasher().finish())
}

/// Fast word-at-a-time 64-bit hash over location bytes plus optional `(mtime, size)`.
fn hash_thumb_key(tag: u8, identity: &[u8], modified: Option<i64>, size: Option<u64>) -> u64 {
    const K: u64 = 0x517cc1b727220a95;
    let mut h = (thumb_seed().rotate_left(5) ^ u64::from(tag)).wrapping_mul(K);
    let (chunks, rem) = identity.as_chunks::<8>();
    for &chunk in chunks {
        let word = u64::from_ne_bytes(chunk);
        h = (h.rotate_left(5) ^ word).wrapping_mul(K);
    }
    if !rem.is_empty() {
        let mut tail = [0_u8; 8];
        tail[..rem.len()].copy_from_slice(rem);
        let word = u64::from_ne_bytes(tail);
        h = (h.rotate_left(5) ^ word ^ (rem.len() as u64)).wrapping_mul(K);
    }
    let (m_tag, m_val) = match modified {
        Some(v) => (1_u64, v.cast_unsigned()),
        None => (0_u64, 0_u64),
    };
    let (s_tag, s_val) = match size {
        Some(v) => (1_u64, v),
        None => (0_u64, 0_u64),
    };
    h = (h.rotate_left(5) ^ ((m_tag << 1) | s_tag)).wrapping_mul(K);
    h = (h.rotate_left(5) ^ m_val).wrapping_mul(K);
    h = (h.rotate_left(5) ^ s_val).wrapping_mul(K);
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51afd7ed558ccd);
    h ^= h >> 33;
    h
}

/// One thumbnail to make.
pub(crate) struct Job {
    pub(crate) target: Target,
    /// The long edge, in pixels, the result may have at most.
    pub(crate) edge: u32,
    pub(crate) cancellation: Cancellation,
    /// Hears the result, on the interface thread.
    pub(crate) done: Box<dyn FnOnce(Made)>,
}

pub(crate) struct Made {
    pub(crate) outcome: Outcome,
    pub(crate) metadata: Option<MediaMetadata>,
}

impl From<Outcome> for Made {
    fn from(outcome: Outcome) -> Self {
        Self {
            outcome,
            metadata: None,
        }
    }
}

const READERS: usize = 4;
const QUEUED: usize = 64;

struct Queued {
    job: Job,
    modified: Option<i64>,
}

/// What the pool starts next.
enum Start {
    Read(Queued),
    Render(Queued),
}

#[derive(Default)]
struct Pool {
    reads: VecDeque<Queued>,
    reading: usize,
    renders: VecDeque<Queued>,
    running: usize,
    heavy: usize,
    model: bool,
}

thread_local! {
    static POOL: RefCell<Pool> = RefCell::new(Pool::default());
}

impl Pool {
    fn enqueue(&mut self, job: Job) {
        let is_camera = matches!(job.target.source, Source::Camera(_));
        let queued = Queued {
            job,
            modified: None,
        };
        if is_camera {
            self.renders.push_back(queued);
        } else {
            self.reads.push_back(queued);
        }
    }

    fn next(&mut self, limit: usize) -> Option<Start> {
        self.next_read()
            .map(Start::Read)
            .or_else(|| self.next_render(limit).map(Start::Render))
    }

    fn next_read(&mut self) -> Option<Queued> {
        if self.reading >= READERS {
            return None;
        }
        while self
            .reads
            .front()
            .is_some_and(|queued| queued.job.cancellation.is_cancelled())
        {
            self.reads.pop_front();
        }
        let queued = self.reads.pop_front()?;
        self.reading += 1;
        Some(queued)
    }

    /// A read finished; one that missed waits for a render.
    fn read(&mut self, missed: Option<Queued>) {
        self.reading = self.reading.saturating_sub(1);
        self.renders.extend(missed);
    }

    fn next_render(&mut self, limit: usize) -> Option<Queued> {
        if self.running >= limit {
            return None;
        }
        let heavy_room = self.heavy < limit.saturating_sub(1).max(1);
        let mut index = 0;
        loop {
            let queued = self.renders.get(index)?;
            if queued.job.cancellation.is_cancelled() {
                self.renders.remove(index)?;
                continue;
            }
            let kind = queued.job.target.kind;
            if self.may_start(kind, heavy_room) {
                let queued = self.renders.remove(index)?;
                self.count(kind, true);
                return Some(queued);
            }
            index += 1;
        }
    }

    fn may_start(&self, kind: Kind, heavy_room: bool) -> bool {
        let model_free = kind != Kind::RenderedModel || !self.model;
        let heavy_free = !kind.heavy() || heavy_room;
        model_free && heavy_free
    }

    fn count(&mut self, kind: Kind, starting: bool) {
        let change = |count: &mut usize| match starting {
            true => *count += 1,
            false => *count = count.saturating_sub(1),
        };
        change(&mut self.running);
        if kind.heavy() {
            change(&mut self.heavy);
        }
        if kind == Kind::RenderedModel {
            self.model = starting;
        }
    }

    fn room(&self, limit: usize) -> usize {
        let held = self.reads.len() + self.reading + self.renders.len() + self.running;
        READERS
            .saturating_sub(self.reading + self.reads.len())
            .min((QUEUED + limit).saturating_sub(held))
    }
}

/// How many more jobs the pool would take now: a view pops no more requests than this.
pub(crate) fn room() -> usize {
    let limit = browser::worker_limit();
    POOL.with_borrow(|pool| pool.room(limit))
}

/// Queues `job`, and starts what the limits allow.
pub(crate) fn submit(job: Job) {
    POOL.with_borrow_mut(|pool| pool.enqueue(job));
    start();
}

/// Updates the thumbnail worker limit and starts any waiting jobs the new limit allows.
pub(crate) fn set_worker_limit(count: usize) {
    browser::set_worker_limit(count);
    start();
}

fn start() {
    let limit = browser::worker_limit();
    let context = glib::MainContext::default();
    let mut started = false;
    while let Some(next) = POOL.with_borrow_mut(|pool| pool.next(limit)) {
        match next {
            Start::Read(queued) => context.spawn_local(read(queued)),
            Start::Render(queued) => context.spawn_local(render(queued)),
        };
        started = true;
    }
    if started {
        // Tasks were attached on the UI thread after GlibLoop prepared its wait; re-query it.
        context.wakeup();
    }
}

/// What a cache read found.
enum Looked {
    /// A thumbnail, decoded, or the job's end without one.
    Done(Outcome),
    /// No thumbnail in the cache: the file's modification time, if it has one.
    Missed(Option<i64>),
}

async fn read(mut queued: Queued) {
    let Source::File(path) = &queued.job.target.source else {
        POOL.with_borrow_mut(|pool| pool.read(Some(queued)));
        start();
        return;
    };
    let path = path.clone();
    let edge = queued.job.edge;
    let cancellation = queued.job.cancellation.clone();
    let looked = gio::spawn_blocking(move || look_up(&path, edge, &cancellation))
        .await
        .unwrap_or(Looked::Done(Outcome::Failed));
    match looked {
        Looked::Done(outcome) => {
            POOL.with_borrow_mut(|pool| pool.read(None));
            (queued.job.done)(outcome.into());
        }
        Looked::Missed(modified) => {
            queued.modified = modified;
            POOL.with_borrow_mut(|pool| pool.read(Some(queued)));
        }
    }
    start();
}

struct FileRender {
    path: PathBuf,
    kind: Kind,
    modified: Option<i64>,
    edge: u32,
    cancellation: Cancellation,
}

async fn render(queued: Queued) {
    let Queued { job, modified } = queued;
    let Job {
        target,
        edge,
        cancellation,
        done,
    } = job;
    let kind = target.kind;
    let made = match target.source {
        Source::File(path) => {
            render_file(FileRender {
                path,
                kind,
                modified,
                edge,
                cancellation,
            })
            .await
        }
        Source::Camera(uri) => render_camera(uri, edge, cancellation).await,
    };
    POOL.with_borrow_mut(|pool| pool.count(kind, false));
    done(made);
    start();
}

async fn render_file(request: FileRender) -> Made {
    let FileRender {
        path,
        kind,
        modified,
        edge,
        cancellation,
    } = request;
    #[cfg(test)]
    let test_render = TEST_RENDER.with_borrow(Clone::clone);
    gio::spawn_blocking(move || {
        if cancellation.is_cancelled() {
            return Outcome::Stopped.into();
        }
        #[cfg(test)]
        if let Some(hook) = test_render {
            return match hook {
                TestRender::Made(hook) => hook(&path, &cancellation),
                TestRender::Rendered(hook) => {
                    let rendered = hook(&path, &cancellation);
                    if cancellation.is_cancelled() {
                        return Outcome::Stopped.into();
                    }
                    finish_file_render(path, modified, edge, rendered)
                }
            };
        }
        let rendered = kind::render(&path, kind, &cancellation);
        if cancellation.is_cancelled() {
            return Outcome::Stopped.into();
        }
        finish_file_render(path, modified, edge, rendered)
    })
    .await
    .unwrap_or_else(|_| Outcome::Failed.into())
}

fn finish_file_render(
    path: PathBuf,
    modified: Option<i64>,
    edge: u32,
    rendered: Result<Thumbnail, String>,
) -> Made {
    match rendered {
        Ok(rendered) => {
            let outcome = decode(&rendered.png, edge);
            if matches!(outcome, Outcome::Ready { .. })
                && let Some(mtime) = modified
            {
                persist::enqueue(path, mtime, rendered.png);
            }
            Made {
                outcome,
                metadata: rendered.metadata,
            }
        }
        Err(error) => made(Err(error), edge),
    }
}

fn uri_is_gphoto2(uri: &str) -> bool {
    glib::Uri::parse_scheme(uri).is_some_and(|scheme| scheme.eq_ignore_ascii_case("gphoto2"))
}

async fn render_camera(uri: String, edge: u32, cancellation: Cancellation) -> Made {
    let fetched = {
        let _preview_turn = uri_is_gphoto2(&uri).then(|| camera_preview::begin(&uri));
        camera::fetch(&uri, &cancellation).await
    };
    if cancellation.is_cancelled() {
        return Outcome::Stopped.into();
    }
    let bytes = match fetched {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::debug!(%error, "no camera thumbnail");
            return Outcome::Failed.into();
        }
    };
    gio::spawn_blocking(move || {
        if cancellation.is_cancelled() {
            return Outcome::Stopped.into();
        }
        let rendered = camera::render_bytes(&bytes, &cancellation);
        if cancellation.is_cancelled() {
            return Outcome::Stopped.into();
        }
        match rendered {
            Ok(png) => decode(&png, edge).into(),
            Err(error) if error == file_activity::HELD_FOR_OPERATION => {
                tracing::debug!(%error, "camera thumbnail held for file operation");
                Outcome::Stopped.into()
            }
            Err(error) => {
                tracing::debug!(%error, "no camera thumbnail");
                Outcome::Failed.into()
            }
        }
    })
    .await
    .unwrap_or_else(|_| Outcome::Failed.into())
}

/// `path`'s thumbnail from the shared cache, at most `edge` pixels on its long side.
fn look_up(path: &Path, edge: u32, cancellation: &Cancellation) -> Looked {
    if cancellation.is_cancelled() {
        return Looked::Done(Outcome::Stopped);
    }
    let modified = std::fs::metadata(path).ok().map(|meta| meta.mtime());
    match modified.and_then(|mtime| thumbnail_cache::lookup(path, mtime)) {
        Some(png) => {
            tracing::debug!("browser thumbnail disk hit");
            Looked::Done(decode(&png, edge))
        }
        None => Looked::Missed(modified),
    }
}

fn made(rendered: Result<Thumbnail, String>, edge: u32) -> Made {
    match rendered {
        Ok(rendered) => Made {
            outcome: decode(&rendered.png, edge),
            metadata: rendered.metadata,
        },
        Err(error) if error == file_activity::HELD_FOR_OPERATION => {
            tracing::debug!(%error, "thumbnail held for file operation");
            Outcome::Stopped.into()
        }
        Err(error) => {
            tracing::debug!(%error, "no thumbnail");
            Outcome::Failed.into()
        }
    }
}

fn thumbnail_pixels(png: &[u8]) -> Option<image::DynamicImage> {
    use rune::image::{
        ColorSpaceConversion, ImageLimits, PngDecodeOptions, png_rgba8_with_options,
    };
    use thumbnail_cache::MAX_CACHED_DIMENSION;

    // A foreign 16-bit PNG must retain its precision until after resizing. IHDR's
    // bit depth only selects the decoder; both paths validate the PNG themselves.
    if png.get(24) == Some(&16) {
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_CACHED_DIMENSION);
        limits.max_image_height = Some(MAX_CACHED_DIMENSION);
        let mut reader =
            image::ImageReader::with_format(std::io::Cursor::new(png), image::ImageFormat::Png);
        reader.limits(limits);
        return reader.decode().ok();
    }
    // Keep the sandbox/cache samples unchanged, including wide-gamut color tags.
    let options = PngDecodeOptions::new()
        .with_limits(ImageLimits::new().with_max_side(MAX_CACHED_DIMENSION))
        .with_color_space_conversion(ColorSpaceConversion::None);
    let rgba = png_rgba8_with_options(png, options).ok()?;
    let (width, height) = rgba.dimensions();
    image::RgbaImage::from_raw(width, height, rgba.into_raw()).map(image::DynamicImage::ImageRgba8)
}

/// The PNG's pixels, scaled down so the long edge is at most `edge`.
fn decode(png: &[u8], edge: u32) -> Outcome {
    let Some(image) = thumbnail_pixels(png) else {
        return Outcome::Failed;
    };
    let edge = edge.max(1);
    let image = if image.width() > edge || image.height() > edge {
        image.resize(edge, edge, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    Outcome::Ready {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    }
}

#[cfg(test)]
type MadeHook = std::sync::Arc<dyn Fn(&Path, &Cancellation) -> Made + Send + Sync>;

#[cfg(test)]
type RenderedHook =
    std::sync::Arc<dyn Fn(&Path, &Cancellation) -> Result<Thumbnail, String> + Send + Sync>;

#[cfg(test)]
#[derive(Clone)]
enum TestRender {
    Made(MadeHook),
    Rendered(RenderedHook),
}

#[cfg(test)]
thread_local! {
    static TEST_RENDER: RefCell<Option<TestRender>> = const { RefCell::new(None) };
}

#[cfg(test)]
pub(crate) struct TestRenderGuard(Option<TestRender>);

#[cfg(test)]
impl Drop for TestRenderGuard {
    fn drop(&mut self) {
        let previous = self.0.take();
        TEST_RENDER.with_borrow_mut(|slot| *slot = previous);
    }
}

#[cfg(test)]
pub(crate) fn install_test_render(
    hook: impl Fn(&Path, &Cancellation) -> Made + Send + Sync + 'static,
) -> TestRenderGuard {
    let previous = TEST_RENDER
        .with_borrow_mut(|slot| slot.replace(TestRender::Made(std::sync::Arc::new(hook))));
    TestRenderGuard(previous)
}

#[cfg(test)]
pub(super) fn install_test_png_render(
    hook: impl Fn(&Path, &Cancellation) -> Result<Thumbnail, String> + Send + Sync + 'static,
) -> TestRenderGuard {
    let previous = TEST_RENDER
        .with_borrow_mut(|slot| slot.replace(TestRender::Rendered(std::sync::Arc::new(hook))));
    TestRenderGuard(previous)
}

#[cfg(test)]
pub(crate) fn pool_counts() -> (usize, usize, usize, usize) {
    POOL.with_borrow(|pool| {
        (
            pool.reads.len(),
            pool.reading,
            pool.renders.len(),
            pool.running,
        )
    })
}

#[cfg(test)]
pub(crate) mod tests;

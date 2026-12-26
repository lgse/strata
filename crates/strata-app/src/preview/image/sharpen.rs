// SPDX-License-Identifier: MIT

//! A sharper render of a zoomed still image, asked for once the zoom settles.

use std::{cell::Cell, rc::Rc, time::Duration};

use rune::Tx;
use strata_components::viewers::viewport::{Mode, ZoomReport};
use strata_core::model::{FileEntry, LoadHandle};
use strata_fs::services::{
    MediaPreviewSize, Preview, PreviewContent, PreviewEvent, PreviewRequest, PreviewRequestId,
};
use strata_preview::sandbox::{CoverFormat, ImageRenderEdge, raw_metadata};

use super::ImageViewer;
use crate::{
    App,
    preview::{load, viewer::Viewer},
    shell,
};

/// How long a zoom rests before the sharper render is asked for.
const SETTLE: f64 = 0.15;
/// Renders round up to this many pixels, so a little more zoom needs no new one.
const STEP: u32 = 256;

thread_local! {
    static NEXT_VIEWER: Cell<u64> = const { Cell::new(1) };
}

/// The render in flight: dropping it cancels the load.
struct Busy {
    serial: u64,
    edge: u32,
    _load: LoadHandle,
}

pub(in crate::preview) struct Sharpen {
    /// Routes replies to this viewer, not a later one.
    id: u64,
    entry: FileEntry,
    /// The longer side of the source, which no render exceeds.
    source_edge: u32,
    /// The longer side of the texture on screen.
    shown_edge: u32,
    /// The edge to ask for, and the clock time the zoom settles at.
    wanted: Option<(u32, f64)>,
    busy: Option<Busy>,
    next_serial: u64,
}

impl Sharpen {
    /// For a local still image with more pixels than its preview shows.
    pub(super) fn new(entry: &FileEntry, source_edge: u32, shown_edge: u32) -> Option<Self> {
        let name = std::path::Path::new(&entry.native_name);
        let still = !strata_fs::services::is_model(entry)
            && CoverFormat::for_name(&entry.native_name).is_none()
            && !raw_metadata::is_raw(name);
        let local = entry.location.native_path().is_some();
        (still && local && source_edge > shown_edge).then(|| Sharpen {
            id: NEXT_VIEWER.with(|next| next.replace(next.get().wrapping_add(1))),
            entry: entry.clone(),
            source_edge,
            shown_edge,
            wanted: None,
            busy: None,
            next_serial: 0,
        })
    }

    #[cfg(test)]
    pub(super) fn rendering(&self) -> bool {
        self.busy.is_some()
    }

    /// Back at the fitted zoom: a render still waiting for the zoom to settle is not needed.
    pub(super) fn unwant(&mut self) {
        self.wanted = None;
    }

    /// The edge a render at `report`'s level needs, when it is worth asking for: only for a
    /// zoom the user chose, so a fitted preview costs one render however large its pane.
    fn edge_for(&self, report: ZoomReport) -> Option<u32> {
        if report.mode != Mode::Free {
            return None;
        }
        let cap = self.source_edge.min(ImageRenderEdge::MAX);
        let drawn = report.drawn_px[0].max(report.drawn_px[1]).ceil() as u32;
        let need = drawn.min(cap);
        let have = self
            .busy
            .as_ref()
            .map_or(self.shown_edge, |busy| busy.edge.max(self.shown_edge));
        // A tenth more detail is not worth a render.
        (need > have + have / 10).then(|| need.next_multiple_of(STEP).min(cap))
    }
}

fn sharpen_mut(app: &mut App, id: u64) -> Option<&mut Sharpen> {
    match &mut app.preview.viewer {
        Viewer::Image(img) => img.sharpen.as_mut().filter(|sharpen| sharpen.id == id),
        _ => None,
    }
}

fn image_mut(app: &mut App) -> Option<&mut ImageViewer> {
    match &mut app.preview.viewer {
        Viewer::Image(img) => Some(img),
        _ => None,
    }
}

pub(super) fn zoomed(app: &mut App, report: ZoomReport, tx: &mut Tx) {
    let Some(sharpen) = image_mut(app).and_then(|img| img.sharpen.as_mut()) else {
        return;
    };
    sharpen.wanted = sharpen
        .edge_for(report)
        .map(|edge| (edge, tx.clock() + SETTLE));
    if sharpen.wanted.is_some() {
        tx.wake_after(Duration::from_secs_f64(SETTLE));
    }
}

pub(in crate::preview) fn poll(app: &mut App, clock: f64, tx: &mut Tx) -> bool {
    let Some(img) = image_mut(app) else {
        return false;
    };
    let Some(sharpen) = img.sharpen.as_mut() else {
        return false;
    };
    if img.viewport.mode() != Mode::Free {
        sharpen.unwant();
        return false;
    }
    let Some((edge, at)) = sharpen.wanted else {
        return false;
    };
    if clock < at {
        tx.wake_after(Duration::from_secs_f64(at - clock));
        return false;
    }
    sharpen.wanted = None;
    request(app, edge);
    false
}

fn request(app: &mut App, edge: u32) {
    let provider = app.preview.loader.provider();
    let later = app.preview.loader.later.clone();
    let Some(sharpen) = image_mut(app).and_then(|img| img.sharpen.as_mut()) else {
        return;
    };
    let serial = sharpen.next_serial;
    sharpen.next_serial = serial.wrapping_add(1);
    let id = sharpen.id;
    let request = PreviewRequest {
        // Apart from the preview's own requests: the reply is routed by its closure.
        id: PreviewRequestId(u64::MAX / 8 + serial),
        entry: sharpen.entry.clone(),
        text_byte_limit: load::TEXT_BYTE_LIMIT,
        render_document: false,
        pdf_page: 0,
        media_size: MediaPreviewSize::for_viewport(
            load::DEFAULT_MEDIA_EDGE,
            load::DEFAULT_MEDIA_EDGE,
            1,
        ),
        image_edge: Some(ImageRenderEdge::new(edge)),
        model_palette: Default::default(),
        model_view: Default::default(),
        archive_password: None,
    };
    let emit = Rc::new(move |event: PreviewEvent| {
        later.then(move |app: &mut App, _: &mut Tx| rendered(app, id, serial, event));
    });
    // Replacing a smaller render in flight drops, and so cancels, it.
    let load = provider.load(request, emit);
    if let Some(sharpen) = sharpen_mut(app, id) {
        sharpen.busy = Some(Busy {
            serial,
            edge,
            _load: load,
        });
    }
}

/// The viewer's state while `serial` is still its render in flight.
fn awaiting(app: &mut App, id: u64, serial: u64) -> Option<&mut Sharpen> {
    sharpen_mut(app, id).filter(|s| s.busy.as_ref().is_some_and(|b| b.serial == serial))
}

/// The preview already shows; a render that cannot be had is not asked for again.
fn give_up(app: &mut App, id: u64, serial: u64) -> bool {
    if let Some(sharpen) = awaiting(app, id, serial) {
        sharpen.busy = None;
        sharpen.source_edge = sharpen.shown_edge;
    }
    false
}

fn rendered(app: &mut App, id: u64, serial: u64, event: PreviewEvent) -> bool {
    if awaiting(app, id, serial).is_none() {
        return false;
    }
    let png = match event {
        PreviewEvent::Progress { .. } => return false,
        PreviewEvent::Ready(Preview {
            content: PreviewContent::Rasterized { png, .. },
            ..
        }) => png,
        _ => return give_up(app, id, serial),
    };
    let later = app.preview.loader.later.clone();
    glib::MainContext::default().spawn_local(async move {
        let decoded = gio::spawn_blocking(move || {
            image::load_from_memory(&png).map(|image| image.into_rgba8())
        })
        .await;
        later.then(move |app: &mut App, _: &mut Tx| match decoded {
            Ok(Ok(rgba)) => show(app, id, serial, rgba),
            _ => give_up(app, id, serial),
        });
    });
    false
}

fn show(app: &mut App, id: u64, serial: u64, rgba: image::RgbaImage) -> bool {
    let cache = app.window.image_cache().cloned();
    let Some(shown_edge) = awaiting(app, id, serial).map(|sharpen| sharpen.shown_edge) else {
        return false;
    };
    let (width, height) = rgba.dimensions();
    let edge = width.max(height);
    // The renderer has no more detail than what shows: asking again would repeat this render.
    if edge <= shown_edge {
        return give_up(app, id, serial);
    }
    let Some(img) = image_mut(app) else {
        return false;
    };
    shell::upload_rgba(
        cache.as_deref(),
        &img.pixels,
        width,
        height,
        rgba.into_raw(),
    );
    if let Some(sharpen) = img.sharpen.as_mut() {
        sharpen.busy = None;
        sharpen.shown_edge = edge;
    }
    true
}

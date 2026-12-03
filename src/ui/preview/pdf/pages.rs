// SPDX-License-Identifier: MIT

use super::*;

/// Pages rendered ahead of and behind the ones on screen.
const PREFETCH_PAGES: i32 = 1;
/// Pages farther than this from the ones on screen drop their image.
const KEEP_PAGES: i32 = 4;
/// Spacing of the points checked down the view for the pages drawn there.
const PICK_STEP: usize = 48;
/// Coalesces binds, scrolling and resizes into one check of what the view shows.
const REFRESH_DELAY: Duration = Duration::from_millis(80);

type PendingPages = Rc<RefCell<HashMap<i32, PreviewRequestId>>>;

/// Renders the bound pages near the view; the list binds far more rows than it shows.
pub(super) struct PageLoader {
    pub(super) viewer: Rc<PdfViewer>,
    pub(super) provider: Rc<dyn PreviewProvider>,
    pub(super) loads: Rc<RefCell<HashMap<i32, LoadHandle>>>,
    pub(super) entry: FileEntry,
    pub(super) render_size: MediaPreviewSize,
    pub(super) initial: RefCell<Option<(i32, Vec<u8>)>>,
    pub(super) next_request: Cell<u64>,
    pub(super) scroll: glib::WeakRef<gtk::ScrolledWindow>,
    pub(super) pending: PendingPages,
    pub(super) refresh_queued: Cell<bool>,
    pub(super) checked_offset: Cell<f64>,
}

struct PageWidgets {
    overlay: gtk::Overlay,
    picture: gtk::Picture,
    spinner: gtk::Spinner,
    text_area: gtk::DrawingArea,
}

impl PageWidgets {
    fn of(item: &gtk::ListItem) -> Option<Self> {
        Self::of_overlay(item.child().and_downcast::<gtk::Overlay>()?)
    }

    fn of_overlay(overlay: gtk::Overlay) -> Option<Self> {
        let picture = overlay.child().and_downcast::<gtk::Picture>()?;
        let spinner = overlay.last_child().and_downcast::<gtk::Spinner>()?;
        let text_area = picture.next_sibling().and_downcast::<gtk::DrawingArea>()?;
        Some(Self {
            overlay,
            picture,
            spinner,
            text_area,
        })
    }

    fn show_placeholder(&self, viewer: &PdfViewer) {
        self.picture.set_paintable(gtk::gdk::Paintable::NONE);
        self.spinner.stop();
        self.spinner.set_visible(false);
        crate::ui::accessibility::set_busy(&self.text_area, true);
        resize_pdf_page(
            &self.overlay,
            &self.picture,
            viewer.page_width.get(),
            viewer.page_ratio.get(),
        );
    }
}

pub(super) fn page_factory(loader: &Rc<PageLoader>) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(Some(&page_widget()));
        }
    });
    let loader_for_bind = loader.clone();
    factory.connect_bind(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            loader_for_bind.bind(item);
        }
    });
    let loader = loader.clone();
    factory.connect_unbind(move |_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            loader.unbind(item.position() as i32);
        }
    });
    factory
}

fn page_widget() -> gtk::Overlay {
    let overlay = gtk::Overlay::new();
    let picture = gtk::Picture::new();
    picture.set_can_shrink(true);
    picture.set_content_fit(gtk::ContentFit::Contain);
    picture.set_hexpand(true);
    picture.set_vexpand(true);
    let text_area = gtk::DrawingArea::new();
    text_area.set_hexpand(true);
    text_area.set_vexpand(true);
    text_area.set_accessible_role(gtk::AccessibleRole::Img);
    super::super::super::accessibility::set_label(&text_area, &crate::i18n::tr("PDF page text"));
    let spinner = gtk::Spinner::new();
    spinner.set_halign(gtk::Align::Center);
    spinner.set_valign(gtk::Align::Center);
    spinner.set_visible(false);
    overlay.set_child(Some(&picture));
    overlay.add_overlay(&text_area);
    overlay.add_overlay(&spinner);
    overlay.set_hexpand(true);
    overlay.set_halign(gtk::Align::Center);
    overlay.set_size_request(-1, PDF_PLACEHOLDER_HEIGHT);
    overlay
}

impl PageLoader {
    /// Re-checks which pages to render whenever the view scrolls or resizes.
    pub(super) fn watch(self: &Rc<Self>, adjustment: &gtk::Adjustment) {
        let loader = Rc::downgrade(self);
        adjustment.connect_value_changed(move |_| {
            if let Some(loader) = loader.upgrade() {
                loader.schedule_refresh();
            }
        });
        let loader = Rc::downgrade(self);
        adjustment.connect_changed(move |_| {
            if let Some(loader) = loader.upgrade() {
                loader.schedule_refresh();
            }
        });
    }

    fn bind(self: &Rc<Self>, item: &gtk::ListItem) {
        let page_index = item.position() as i32;
        let Some(page) = PageWidgets::of(item) else {
            return;
        };
        crate::ui::accessibility::set_description(&page.overlay, None);
        page.show_placeholder(&self.viewer);
        draw_selection(&page.text_area, page_index, &self.viewer);
        self.viewer.pages.borrow_mut().insert(
            page_index,
            (
                page.overlay.clone(),
                page.picture.clone(),
                page.text_area.clone(),
            ),
        );
        if let Some(png) = self.take_initial(page_index) {
            self.target(page_index, &page).show_page(png, None);
        }
        self.schedule_refresh();
    }

    fn take_initial(&self, page_index: i32) -> Option<Vec<u8>> {
        let is_initial_page = self
            .initial
            .borrow()
            .as_ref()
            .is_some_and(|(page, _)| *page == page_index);
        let cached = if is_initial_page {
            self.initial.borrow_mut().take()
        } else {
            None
        };
        cached.map(|(_, png)| png)
    }

    fn schedule_refresh(self: &Rc<Self>) {
        if self.refresh_queued.replace(true) {
            return;
        }
        let loader = Rc::downgrade(self);
        glib::timeout_add_local_once(REFRESH_DELAY, move || {
            if let Some(loader) = loader.upgrade() {
                loader.refresh_queued.set(false);
                loader.refresh();
            }
        });
    }

    /// Requests the pages on screen and beside them, nearest first, and drops far
    /// images. Only one heavy render runs at a time and a started one cannot be cut
    /// short, so nothing starts while the view moves more than a screen per check,
    /// and queued renders are cancelled once their page leaves the screen.
    fn refresh(self: &Rc<Self>) {
        let Some((first, last)) = self.shown_pages() else {
            return;
        };
        let moving_fast = self.moved_a_screen();
        let distance = |page: i32| (first - page).max(page - last).max(0);
        let mut wanted = Vec::new();
        let mut stale = Vec::new();
        for (&page, (_, picture, _)) in self.viewer.pages.borrow().iter() {
            let rendered = picture.paintable().is_some();
            let pending = self.pending.borrow().contains_key(&page);
            let near = distance(page) <= PREFETCH_PAGES;
            let should_start = near && !rendered && !pending && !moving_fast;
            let left_view = pending && !near;
            let image_too_far = rendered && distance(page) > KEEP_PAGES;
            if should_start {
                wanted.push(page);
            } else if left_view || image_too_far {
                stale.push(page);
            }
        }
        for page in stale {
            self.release(page);
        }
        wanted.sort_by_key(|page| distance(*page));
        for page in wanted {
            self.request_page(page);
        }
        if moving_fast {
            self.schedule_refresh();
        }
    }

    fn moved_a_screen(&self) -> bool {
        let Some(scroll) = self.scroll.upgrade() else {
            return false;
        };
        let adjustment = scroll.vadjustment();
        let offset = adjustment.value();
        (offset - self.checked_offset.replace(offset)).abs() > adjustment.page_size()
    }

    /// The first and last page on screen, from what is drawn down the middle of the
    /// view. Row boxes cannot tell: rows the list keeps bound off screen hold empty
    /// or stale boxes.
    fn shown_pages(&self) -> Option<(i32, i32)> {
        let scroll = self.scroll.upgrade()?;
        let x = f64::from(scroll.width()) / 2.0;
        let height = scroll.height();
        let pages = self.viewer.pages.borrow();
        let page_at = |y: i32| {
            let mut widget = scroll.pick(
                x,
                f64::from(y),
                gtk::PickFlags::INSENSITIVE | gtk::PickFlags::NON_TARGETABLE,
            )?;
            loop {
                if let Some((page, _)) = pages
                    .iter()
                    .find(|(_, (overlay, _, _))| overlay.upcast_ref::<gtk::Widget>() == &widget)
                {
                    return Some(*page);
                }
                widget = widget.parent()?;
            }
        };
        let shown: Vec<i32> = (0..height)
            .step_by(PICK_STEP)
            .chain([height - 1])
            .filter_map(page_at)
            .collect();
        Some((*shown.iter().min()?, *shown.iter().max()?))
    }

    fn widgets(&self, page_index: i32) -> Option<PageWidgets> {
        let overlay = self.viewer.pages.borrow().get(&page_index)?.0.clone();
        PageWidgets::of_overlay(overlay)
    }

    fn release(&self, page_index: i32) {
        self.loads.borrow_mut().remove(&page_index);
        self.pending.borrow_mut().remove(&page_index);
        if let Some(page) = self.widgets(page_index) {
            page.show_placeholder(&self.viewer);
        }
    }

    fn target(&self, page_index: i32, page: &PageWidgets) -> PageTarget {
        let request_id = PreviewRequestId(self.next_request.get());
        self.next_request
            .set(self.next_request.get().saturating_add(1));
        self.pending.borrow_mut().insert(page_index, request_id);
        PageTarget {
            request_id,
            page_index,
            overlay: page.overlay.downgrade(),
            picture: page.picture.downgrade(),
            spinner: page.spinner.downgrade(),
            text_area: page.text_area.downgrade(),
            layers: self.viewer.layers.clone(),
            page_width: self.viewer.page_width.clone(),
            pending: self.pending.clone(),
        }
    }

    fn request_page(&self, page_index: i32) {
        let Some(page) = self.widgets(page_index) else {
            return;
        };
        page.spinner.set_visible(true);
        page.spinner.start();
        let target = self.target(page_index, &page);
        let request_id = target.request_id;
        let loads_for_event = self.loads.clone();
        let emit = Rc::new(move |event| {
            loads_for_event.borrow_mut().remove(&page_index);
            target.receive(event);
        });
        let load = self.provider.load(
            PreviewRequest {
                id: request_id,
                entry: self.entry.clone(),
                text_byte_limit: TEXT_BYTE_LIMIT,
                render_document: false,
                pdf_page: page_index,
                media_size: self.render_size,
                model_palette: super::super::super::theme::ThemeManager::shared()
                    .active_model_palette(),
                model_view: Default::default(),
                archive_password: None,
            },
            emit,
        );
        self.loads.borrow_mut().insert(page_index, load);
    }

    fn unbind(&self, page: i32) {
        self.loads.borrow_mut().remove(&page);
        self.pending.borrow_mut().remove(&page);
        self.viewer.pages.borrow_mut().remove(&page);
        pdf_drop_unselected_layer(&self.viewer.layers, &self.viewer.ranges, page);
    }
}

/// Paints the selection runs of `page_index` over its rendered image.
fn draw_selection(text_area: &gtk::DrawingArea, page_index: i32, viewer: &PdfViewer) {
    let layers = viewer.layers.clone();
    let ranges = viewer.ranges.clone();
    text_area.set_draw_func(move |_, cr, width, height| {
        let Some(layer) = layers.borrow().get(&page_index).cloned() else {
            return;
        };
        let Some(&(start, end)) = ranges.borrow().get(&page_index) else {
            return;
        };
        if start == end {
            return;
        }
        let Some(color) = pdf_selection_color() else {
            return;
        };
        let (ox, oy, s) = pdf_text::image_bounds(&layer, f64::from(width), f64::from(height));
        cr.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            0.42,
        );
        for [x1, y1, x2, y2] in pdf_text::selection_runs(&layer, start, end) {
            let (rx, ry) = (ox + f64::from(x1) * s, oy + f64::from(y1) * s);
            let (rw, rh) = (f64::from(x2 - x1) * s, f64::from(y2 - y1) * s);
            let pad = rh * 0.06;
            rounded_rect(
                cr,
                (rx - pad, ry - pad, rw + pad * 2.0, rh + pad * 2.0),
                (rh * 0.16).min(3.0),
            );
        }
        let _ = cr.fill();
    });
}

fn pdf_selection_color() -> Option<gtk::gdk::RGBA> {
    crate::ui::theme::ThemeManager::shared()
        .current_tokens()
        .and_then(|tokens| gtk::gdk::RGBA::parse(&tokens.accent).ok())
}

fn rounded_rect(cr: &cairo::Context, (x, y, w, h): (f64, f64, f64, f64), r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, 3.0 * FRAC_PI_2);
    cr.close_path();
}

/// The page a render request answers; a released or rebound page ignores it.
#[derive(Clone)]
struct PageTarget {
    request_id: PreviewRequestId,
    page_index: i32,
    overlay: glib::WeakRef<gtk::Overlay>,
    picture: glib::WeakRef<gtk::Picture>,
    spinner: glib::WeakRef<gtk::Spinner>,
    text_area: glib::WeakRef<gtk::DrawingArea>,
    layers: Rc<RefCell<PdfLayers>>,
    page_width: Rc<Cell<i32>>,
    pending: PendingPages,
}

impl PageTarget {
    fn is_current(&self) -> bool {
        self.pending.borrow().get(&self.page_index) == Some(&self.request_id)
    }

    fn receive(&self, event: PreviewEvent) {
        if !self.is_current() {
            return;
        }
        match event {
            PreviewEvent::Ready(Preview {
                request_id: response_id,
                content:
                    PreviewContent::Pdf {
                        png,
                        page,
                        text_layer,
                        ..
                    },
                ..
            }) if response_id == self.request_id && page == self.page_index => {
                self.show_page(png, text_layer);
            }
            PreviewEvent::Failed {
                request_id: response_id,
                ..
            } if response_id == self.request_id => {
                if let Some(overlay) = self.overlay.upgrade() {
                    crate::ui::accessibility::set_description(
                        &overlay,
                        Some(&crate::i18n::tr("Unable to render this PDF page")),
                    );
                }
                self.finish(false);
            }
            PreviewEvent::Progress { .. }
            | PreviewEvent::Ready(_)
            | PreviewEvent::Failed { .. }
            | PreviewEvent::NeedsPassword { .. } => {}
        }
    }

    /// Decodes off the main thread: a page image takes longer than a frame to decode.
    fn show_page(&self, png: Vec<u8>, text_layer: Option<Arc<PdfTextLayer>>) {
        if let Some(layer) = text_layer {
            self.layers.borrow_mut().insert(self.page_index, layer);
            if let Some(area) = self.text_area.upgrade() {
                area.queue_draw();
            }
        }
        let target = self.clone();
        glib::spawn_future_local(async move {
            let decoded = gio::spawn_blocking(move || decode_page(&png))
                .await
                .ok()
                .flatten();
            if !target.is_current() {
                return;
            }
            let shown = decoded.is_some();
            if let (Some(image), Some(overlay), Some(picture)) =
                (decoded, target.overlay.upgrade(), target.picture.upgrade())
            {
                set_pdf_page_texture(
                    &overlay,
                    &picture,
                    &page_texture(image),
                    target.page_width.get(),
                );
            }
            target.finish(shown);
        });
    }

    /// A failed page stays pending, so it is not requested again until it scrolls away.
    fn finish(&self, shown: bool) {
        if shown {
            self.pending.borrow_mut().remove(&self.page_index);
        }
        if let Some(spinner) = self.spinner.upgrade() {
            spinner.stop();
            spinner.set_visible(false);
        }
        if let Some(area) = self.text_area.upgrade() {
            crate::ui::accessibility::set_busy(&area, false);
        }
    }
}

struct PagePixels {
    width: u32,
    height: u32,
    format: gtk::gdk::MemoryFormat,
    bytes: Vec<u8>,
}

/// Keeps RGB and RGBA pixels as decoded; converting them costs as much as decoding.
fn decode_page(png: &[u8]) -> Option<PagePixels> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
    let (width, height) = (image.width(), image.height());
    let (format, bytes) = match image {
        image::DynamicImage::ImageRgb8(pixels) => {
            (gtk::gdk::MemoryFormat::R8g8b8, pixels.into_raw())
        }
        image::DynamicImage::ImageRgba8(pixels) => {
            (gtk::gdk::MemoryFormat::R8g8b8a8, pixels.into_raw())
        }
        other => (
            gtk::gdk::MemoryFormat::R8g8b8a8,
            other.into_rgba8().into_raw(),
        ),
    };
    Some(PagePixels {
        width,
        height,
        format,
        bytes,
    })
}

fn page_texture(pixels: PagePixels) -> gtk::gdk::Texture {
    let stride = pixels.bytes.len() / pixels.height.max(1) as usize;
    gtk::gdk::MemoryTexture::new(
        pixels.width as i32,
        pixels.height as i32,
        pixels.format,
        &glib::Bytes::from_owned(pixels.bytes),
        stride,
    )
    .upcast()
}

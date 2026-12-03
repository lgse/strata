// SPDX-License-Identifier: MIT

use super::*;

pub(super) const PDF_PLACEHOLDER_HEIGHT: i32 = 560;

pub(super) fn set_pdf_page_texture(
    overlay: &gtk::Overlay,
    picture: &gtk::Picture,
    texture: &gtk::gdk::Texture,
    target_width: i32,
) {
    picture.set_paintable(Some(texture));
    resize_pdf_page(overlay, picture, target_width, 0.0);
}

/// Reads the width-to-height ratio from a PNG header without decoding the image.
pub(super) fn png_ratio(png: &[u8]) -> f64 {
    let dimension = |at: usize| {
        png.get(at..at + 4)
            .and_then(|bytes| bytes.try_into().ok())
            .map_or(0, u32::from_be_bytes)
    };
    let (width, height) = (dimension(16), dimension(20));
    if png.get(12..16) == Some(b"IHDR".as_slice()) && width > 0 && height > 0 {
        f64::from(width) / f64::from(height)
    } else {
        0.0
    }
}

pub(super) fn pdf_zoom_after_scroll(current: f64, dy: f64) -> f64 {
    (current * (-dy * 0.14).exp()).clamp(PDF_MIN_ZOOM, PDF_MAX_ZOOM)
}

pub(super) fn pdf_page_width(scroll: &gtk::ScrolledWindow, zoom: f64) -> i32 {
    let fit_width = scroll
        .width()
        .min(media_layout::MAX_CONTENT_WIDTH)
        .saturating_sub(PDF_PAGE_GAP * 2)
        .max(1);
    (f64::from(fit_width) * zoom).round() as i32
}

pub(super) fn resize_pdf_pages(pages: &PdfPages, width: i32, placeholder_ratio: f64) {
    for (overlay, picture, _) in pages.values() {
        resize_pdf_page(overlay, picture, width, placeholder_ratio);
    }
}

/// Sizes a page from its image, or from `placeholder_ratio` until the image arrives.
pub(super) fn resize_pdf_page(
    overlay: &gtk::Overlay,
    picture: &gtk::Picture,
    target_width: i32,
    placeholder_ratio: f64,
) {
    let image_ratio = picture
        .paintable()
        .map(|paintable| (paintable.intrinsic_width(), paintable.intrinsic_height()))
        .filter(|(width, height)| *width > 0 && *height > 0)
        .map(|(width, height)| f64::from(width) / f64::from(height));
    let width = if target_width > 0 {
        target_width
    } else if overlay.width() > 1 {
        overlay.width()
    } else if image_ratio.is_some() {
        return;
    } else {
        -1
    };
    let ratio = image_ratio.unwrap_or(placeholder_ratio);
    let height = if width > 0 && ratio > 0.0 {
        (f64::from(width) / ratio).round() as i32
    } else {
        PDF_PLACEHOLDER_HEIGHT
    };
    overlay.set_size_request(width, height);
}

pub(super) fn preserve_pdf_view_center(scroll: &gtk::ScrolledWindow, factor: f64) {
    let horizontal = scroll.hadjustment();
    let vertical = scroll.vadjustment();
    let horizontal_center = horizontal.value() + horizontal.page_size() / 2.0;
    let vertical_center = vertical.value() + vertical.page_size() / 2.0;
    glib::idle_add_local_once(glib::clone!(
        #[weak]
        scroll,
        move || {
            set_adjustment_value(
                &scroll.hadjustment(),
                horizontal_center * factor - scroll.hadjustment().page_size() / 2.0,
            );
            set_adjustment_value(
                &scroll.vadjustment(),
                vertical_center * factor - scroll.vadjustment().page_size() / 2.0,
            );
        }
    ));
}

pub(super) fn set_adjustment_value(adjustment: &gtk::Adjustment, value: f64) {
    let maximum = (adjustment.upper() - adjustment.page_size()).max(adjustment.lower());
    adjustment.set_value(value.clamp(adjustment.lower(), maximum));
}

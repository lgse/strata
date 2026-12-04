// SPDX-License-Identifier: MIT

//! C14 [`ImageView`] adapter for still images, SVGs, and sandboxed covers (`PreviewContent::Rasterized`).

use rune::{Cx, El, ImageCache, Pixels};
use strata_components::viewers::{
    image::ImageView,
    layout::MAX_UPSCALE,
    viewport::{Mode, ViewportState},
};
use strata_core::{
    i18n::tr,
    model::{FileEntry, MetadataValue},
};

use crate::{App, shell};

/// Key of the still-image viewer inside the preview drawer.
pub(crate) const IMAGE_KEY: &str = "preview-image";

const MAX_GPU_EDGE: u32 = 8192;

pub(super) struct ImageViewer {
    pub(super) viewport: ViewportState,
    pixels: Pixels,
    name: String,
    size_px: [u32; 2],
    has_alpha: bool,
}

fn positive_size(size: Option<(u32, u32)>) -> Option<[u32; 2]> {
    size.filter(|&(w, h)| w > 0 && h > 0).map(|(w, h)| [w, h])
}

impl ImageViewer {
    pub(super) fn from_png(
        entry: &FileEntry,
        png: &[u8],
        source_size: Option<(u32, u32)>,
        cache: Option<&ImageCache>,
    ) -> Result<Self, String> {
        let decoded = image::load_from_memory(png).map_err(|err| err.to_string())?;
        let decoded_w = decoded.width().max(1);
        let decoded_h = decoded.height().max(1);
        let decoded_has_alpha = decoded.color().has_alpha();
        let uploaded = if decoded_w > MAX_GPU_EDGE || decoded_h > MAX_GPU_EDGE {
            decoded.resize(
                MAX_GPU_EDGE,
                MAX_GPU_EDGE,
                image::imageops::FilterType::Triangle,
            )
        } else {
            decoded
        };
        let rgba = uploaded.to_rgba8();
        let has_alpha = decoded_has_alpha && rgba.pixels().any(|p| p.0[3] < 255);
        let (tex_w, tex_h) = (rgba.width(), rgba.height());
        let pixels = Pixels::new();
        shell::upload_rgba(cache, &pixels, tex_w, tex_h, rgba.into_raw());

        let mut viewport = ViewportState::new(viewport_mode(entry));
        viewport.set_content(Some([decoded_w as f32, decoded_h as f32]));

        let entry_size = match entry.image_dimensions {
            MetadataValue::Known(dims) => Some(dims),
            MetadataValue::Unknown | MetadataValue::Unavailable => None,
        };
        let size_px = positive_size(source_size)
            .or_else(|| positive_size(entry_size))
            .unwrap_or([decoded_w, decoded_h]);

        Ok(Self {
            viewport,
            pixels,
            name: image_label(entry),
            size_px,
            has_alpha,
        })
    }

    pub(super) fn reset(&mut self) {
        let _ = self.viewport.reset();
    }
}

fn viewport_mode(entry: &FileEntry) -> Mode {
    if strata_fs::services::ModelFormat::for_name(&entry.native_name)
        == Some(strata_fs::services::ModelFormat::Gcode)
    {
        Mode::ScaleDown
    } else {
        Mode::FitMax(MAX_UPSCALE)
    }
}

fn image_label(entry: &FileEntry) -> String {
    if strata_fs::services::is_model(entry) {
        tr("Model preview")
    } else if strata_preview::sandbox::CoverFormat::for_name(&entry.native_name).is_some() {
        tr("Cover preview")
    } else {
        entry.display_name.clone()
    }
}

pub(super) fn build_view(
    viewer: &ImageViewer,
    app: &App,
    cx: &mut Cx<App>,
    access: fn(&mut App) -> &mut ViewportState,
) -> El {
    ImageView::new(&viewer.viewport, access)
        .key(IMAGE_KEY)
        .pixels(&viewer.pixels)
        .name(viewer.name.clone())
        .size_px(viewer.size_px)
        .transparent(viewer.has_alpha)
        .drag_source(crate::dnd::binder(app), crate::dnd::preview_drag_source())
        .build(&app.look, cx)
}

#[cfg(test)]
mod tests;

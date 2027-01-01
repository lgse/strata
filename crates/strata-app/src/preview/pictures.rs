// SPDX-License-Identifier: MIT

use rune::Tx;
use strata_core::{i18n::tr, model::FileEntry};
use strata_fs::services::{Preview, PreviewContent};

use super::{image::ImageViewer, media, model, pdf, route, viewer::Viewer};
use crate::App;

/// A preview that is a picture or a player: an image, a model, a route, media or a PDF page.
pub(super) fn viewer(app: &mut App, loaded: Preview, tx: &mut Tx) -> Viewer {
    let Preview {
        entry,
        content_type,
        content,
        ..
    } = loaded;
    match content {
        PreviewContent::Rasterized { png, source_size } => {
            let mut viewer = rasterized(app, &entry, &png, source_size);
            if let Viewer::Image(img) = &mut viewer {
                img.rotatable = content_type.starts_with("image/");
            }
            viewer
        }
        PreviewContent::Model { png, mesh } => model::ready(app, entry, png, mesh),
        PreviewContent::Route { preview } => route::ready(app, entry, preview),
        PreviewContent::SandboxedMedia { media } => {
            let arrived = media::Arrived {
                entry,
                content_type,
                media,
            };
            media::ready(app, arrived, tx)
        }
        PreviewContent::Pdf {
            png,
            page,
            pages,
            text_layer,
        } => pdf::viewer(entry, (&png, page, pages), text_layer),
        PreviewContent::Image => unavailable(Some("The sandboxed renderer returned no preview")),
        PreviewContent::Media => {
            let reason = "The sandboxed renderer returned no preview";
            if let Some(family) = media::sequence::family_of_type(&content_type) {
                media::failed(app, entry, family, reason, tx)
            } else {
                unavailable(Some(reason))
            }
        }
        PreviewContent::Unsupported if app.is_preview_window() => Viewer::Message {
            title: tr("No preview available."),
            detail: None,
            can_open: false,
        },
        PreviewContent::Unsupported => Viewer::Message {
            title: tr("No visual preview"),
            detail: Some(tr("Metadata is available for this file type.")),
            can_open: false,
        },
        PreviewContent::Archive { .. }
        | PreviewContent::Text { .. }
        | PreviewContent::Document { .. }
        | PreviewContent::Rendered { .. } => unavailable(None),
    }
}

fn unavailable(reason: Option<&str>) -> Viewer {
    match reason {
        Some(reason) => Viewer::unavailable_message(reason, false),
        None => Viewer::unavailable(None, false),
    }
}

fn rasterized(app: &App, entry: &FileEntry, png: &[u8], source_size: Option<(u32, u32)>) -> Viewer {
    let cache = app.window.image_cache().map(std::sync::Arc::as_ref);
    match ImageViewer::from_png(entry, png, source_size, cache) {
        Ok(img) => Viewer::Image(Box::new(img)),
        Err(detail) => Viewer::unavailable(Some(detail), false),
    }
}

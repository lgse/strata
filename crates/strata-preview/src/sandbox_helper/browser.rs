// SPDX-License-Identifier: MIT
//! Renders for the file browser's thumbnail and metadata worker.

use std::path::Path;

use super::{
    appimage, document_media, executable,
    raster::{
        image_dimensions, image_dimensions_with_jpeg, render_camera_raw, render_camera_raw_preview,
        render_jpeg_thumbnail, render_raster,
    },
    raw_metadata, read_media_metadata, render_media, video_stream_metadata,
};
#[cfg(feature = "previews")]
use super::{model, pdf::render_pdf_thumbnail, svg_source};
use crate::sandbox::browser::wire::{Operation, Response};
#[cfg(feature = "previews")]
use crate::services::ModelFormat;

fn encode_dimensions((width, height): (i32, i32)) -> Vec<u8> {
    video_stream_metadata(width, height).unwrap_or_default()
}

fn raster_image(input: &Path, response: &mut Response) {
    let (size, jpeg) = match image_dimensions_with_jpeg(input) {
        Some((size, jpeg)) => (Some(size), jpeg),
        None => (None, false),
    };
    if let Some(size) = size {
        response.metadata = encode_dimensions(size);
    }
    let fast = if jpeg {
        render_jpeg_thumbnail(input, 256, size)
    } else {
        None
    };
    response.png = fast
        .or_else(|| render_raster(input, 256, size).ok())
        .unwrap_or_default();
}

fn image(input: &Path, response: &mut Response) {
    // glycin's nested sandbox cannot run here; use resvg first.
    #[cfg(feature = "previews")]
    if let Some(source) = svg_source(input)
        && let Ok(rendered) = document_media::svg(&source, 256)
    {
        response.metadata = encode_dimensions((rendered.width, rendered.height));
        response.png = rendered.png;
    }
    if response.png.is_empty() {
        raster_image(input, response);
    }
}

fn image_metadata(input: &Path) -> Vec<u8> {
    #[cfg(feature = "previews")]
    if let Some(dimensions) =
        svg_source(input).and_then(|source| document_media::svg_dimensions(&source))
    {
        return encode_dimensions(dimensions);
    }
    image_dimensions(input)
        .map(encode_dimensions)
        .or_else(|| read_media_metadata(input).ok())
        .unwrap_or_default()
}

fn metadata(input: &Path, operation: Operation) -> Option<Vec<u8>> {
    match operation {
        Operation::ImageMetadata => Some(image_metadata(input)),
        Operation::MediaMetadata => Some(read_media_metadata(input).unwrap_or_default()),
        Operation::RawMetadata => Some(raw_metadata::read(input).unwrap_or_default()),
        _ => None,
    }
}

#[cfg(feature = "previews")]
fn model_format(operation: Operation) -> Option<ModelFormat> {
    match operation {
        Operation::ThreeMfThumbnail => Some(ModelFormat::ThreeMf),
        Operation::GcodeThumbnail => Some(ModelFormat::Gcode),
        Operation::FreeCadThumbnail => Some(ModelFormat::FreeCad),
        _ => None,
    }
}

fn thumbnail(input: &Path, operation: Operation) -> Option<Result<Vec<u8>, String>> {
    Some(match operation {
        Operation::Raw => render_camera_raw(input, 256),
        #[cfg(feature = "previews")]
        Operation::Pdf => render_pdf_thumbnail(input, 256),
        Operation::Video => render_media(input, 256),
        Operation::AppImage => appimage::render(input, 256),
        Operation::Executable => executable::render(input),
        #[cfg(feature = "previews")]
        _ => {
            let format = model_format(operation)?;
            model::thumbnail(input, format, (256, 256), &|_| {})
        }
        #[cfg(not(feature = "previews"))]
        _ => return None,
    })
}

fn preview_image(input: &Path, response: &mut Response) {
    if let Ok(rendered) =
        document_media::image_with_size(input, crate::sandbox::ImageRenderEdge::DEFAULT)
    {
        if let Some(size) = rendered.source_size {
            response.metadata = encode_dimensions(size);
        }
        response.png = rendered.png;
    }
}

fn preview_raw(input: &Path, response: &mut Response) {
    if let Ok(png) = render_camera_raw_preview(input, 800) {
        if let Some(size) = raw_metadata::source_dimensions(input) {
            response.metadata = encode_dimensions(size);
        }
        response.png = png;
    }
}

fn preview(input: &Path, operation: Operation) -> Option<Result<Vec<u8>, String>> {
    #[cfg(not(feature = "previews"))]
    {
        let _ = (input, operation);
        None
    }
    #[cfg(feature = "previews")]
    Some(match operation {
        Operation::DocumentMermaid => document_media::mermaid(input),
        Operation::DocumentMath => document_media::math(input, true),
        Operation::DocumentMathInline => document_media::math(input, false),
        _ => return None,
    })
}

pub fn browser_render(input: &Path, operation: Operation) -> Response {
    let mut response = Response::default();
    if operation == Operation::Image {
        image(input, &mut response);
    } else if operation == Operation::PreviewImage {
        preview_image(input, &mut response);
    } else if operation == Operation::PreviewRaw {
        preview_raw(input, &mut response);
    } else if let Some(metadata) = metadata(input, operation) {
        response.metadata = metadata;
    } else if let Some(png) = thumbnail(input, operation).or_else(|| preview(input, operation)) {
        response.png = png.unwrap_or_default();
    }
    response
}

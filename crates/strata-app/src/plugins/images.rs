// SPDX-License-Identifier: MIT

//! Off-UI-thread bounded decoding for plugin-referenced images (`ImageSource`).
//!
//! Keeps `strata-components` completely I/O-free while enforcing strict byte, dimension,
//! and pixel-count caps on decoded plugin images.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;

use strata_components::luau_view::state::{
    MAX_IMAGE_DIMENSION, MAX_IMAGE_ENCODED_BYTES, MAX_IMAGE_PIXELS, MAX_IMAGE_RGBA_BYTES,
    validate_encoded_image, validate_rgba_buffer,
};
use strata_plugin_ir::{ImageSource, SimplePreview, ViewNode};

/// Maximum number of distinct `ImageSource::Path` images decoded per panel render.
const MAX_PANEL_PATH_IMAGES: usize = 32;

/// Decoded RGBA8 image produced on the Luau worker thread for UI-thread upload.
#[derive(Clone, Debug)]
pub(crate) struct DecodedPluginImage {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
    pub(crate) has_alpha: bool,
}

/// Decodes a Tier 1 [`SimplePreview`] image source on the worker thread.
pub(crate) fn decode_simple_image(preview: &SimplePreview) -> Option<DecodedPluginImage> {
    let img = preview.image.as_ref()?;
    decode_image_source(&img.source)
}

/// Collects and decodes every unique [`ImageSource::Path`] referenced by `node`.
pub(crate) fn decode_panel_path_images(node: &ViewNode) -> HashMap<String, DecodedPluginImage> {
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    collect_path_sources(node, &mut paths, &mut seen);

    let mut decoded = HashMap::new();
    for raw_path in paths {
        if let Some(img) = decode_path_image(&raw_path) {
            decoded.insert(raw_path, img);
        }
    }
    decoded
}

fn collect_path_sources(node: &ViewNode, out: &mut Vec<String>, seen: &mut HashSet<String>) {
    if out.len() >= MAX_PANEL_PATH_IMAGES {
        return;
    }
    match node {
        ViewNode::Image {
            source: ImageSource::Path(p),
            ..
        }
        | ViewNode::ImageViewport {
            source: ImageSource::Path(p),
            ..
        } => {
            if seen.insert(p.clone()) {
                out.push(p.clone());
            }
        }
        ViewNode::Row { children, .. }
        | ViewNode::Col { children, .. }
        | ViewNode::Stack { children, .. }
        | ViewNode::Box { children, .. }
        | ViewNode::Scroll { children, .. }
        | ViewNode::Grid { children, .. } => {
            for child in children {
                collect_path_sources(child, out, seen);
                if out.len() >= MAX_PANEL_PATH_IMAGES {
                    break;
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn decode_image_source(source: &ImageSource) -> Option<DecodedPluginImage> {
    match source {
        ImageSource::Path(path) => decode_path_image(path),
        ImageSource::PngBytes(bytes) => decode_encoded_bytes(bytes),
        ImageSource::Rgba {
            width,
            height,
            bytes,
        } => {
            if !validate_rgba_buffer(
                *width,
                *height,
                bytes,
                MAX_IMAGE_DIMENSION,
                MAX_IMAGE_RGBA_BYTES,
            ) {
                return None;
            }
            let has_alpha = bytes.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
            Some(DecodedPluginImage {
                width: *width,
                height: *height,
                rgba: bytes.clone(),
                has_alpha,
            })
        }
    }
}

pub(crate) fn decode_path_image(raw_path: &str) -> Option<DecodedPluginImage> {
    if raw_path.is_empty() || raw_path.contains('\0') {
        return None;
    }
    let canonical = fs::canonicalize(Path::new(raw_path)).ok()?;
    let meta = fs::metadata(&canonical).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_ENCODED_BYTES as u64 {
        return None;
    }
    let file = fs::File::open(&canonical).ok()?;
    let mut buf = Vec::with_capacity(meta.len().min(MAX_IMAGE_ENCODED_BYTES as u64) as usize);
    let mut reader = file.take((MAX_IMAGE_ENCODED_BYTES + 1) as u64);
    reader.read_to_end(&mut buf).ok()?;
    if buf.len() > MAX_IMAGE_ENCODED_BYTES {
        return None;
    }
    decode_encoded_bytes(&buf)
}

fn decode_encoded_bytes(bytes: &[u8]) -> Option<DecodedPluginImage> {
    if !validate_encoded_image(bytes) {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_IMAGE_RGBA_BYTES as u64);
    reader.limits(limits);

    let decoded = reader.decode().ok()?;
    let w = decoded.width();
    let h = decoded.height();
    let pixels = u64::from(w).saturating_mul(u64::from(h));
    if w == 0 || h == 0 || w > MAX_IMAGE_DIMENSION || h > MAX_IMAGE_DIMENSION {
        return None;
    }
    if pixels > MAX_IMAGE_PIXELS {
        return None;
    }
    let decoded_has_alpha = decoded.color().has_alpha();
    let rgba = decoded.to_rgba8();
    let has_alpha = decoded_has_alpha && rgba.pixels().any(|p| p.0[3] < 255);
    Some(DecodedPluginImage {
        width: w,
        height: h,
        rgba: rgba.into_raw(),
        has_alpha,
    })
}

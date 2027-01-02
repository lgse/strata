// SPDX-License-Identifier: MIT

use std::{
    fs,
    io::{self, Seek},
    path::Path,
    process::{Command, Stdio},
};

use gdk_pixbuf::prelude::*;
use image::{
    AnimationDecoder, DynamicImage, ImageDecoder, Limits, RgbImage,
    codecs::{
        gif::GifDecoder,
        png::{CompressionType, FilterType, PngEncoder},
        webp::WebPDecoder,
    },
    metadata::Orientation,
};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{colorspace::ColorSpace, options::DecoderOptions},
};

use super::{
    isobmff,
    process::{bounded_output, read_limited, successful_stdout},
};
use crate::sandbox::{FILE_SIZE_LIMIT_BYTES, MAX_OUTPUT_BYTES};

const RGBA_CHANNELS: u64 = 4;

const MAX_DECODED_PIXELS: u64 = FILE_SIZE_LIMIT_BYTES / RGBA_CHANNELS;

pub fn exceeds_decoded_frame_budget(width: i32, height: i32) -> bool {
    let width = u64::try_from(width).unwrap_or(0);
    let height = u64::try_from(height).unwrap_or(0);
    width.saturating_mul(height) > MAX_DECODED_PIXELS
}

fn positive_dimensions(width: i32, height: i32) -> Option<(i32, i32)> {
    (width > 0 && height > 0).then_some((width, height))
}

fn read_byte<R: io::Read>(reader: &mut R) -> Option<u8> {
    let mut byte = [0u8; 1];
    reader.read_exact(&mut byte).ok()?;
    Some(byte[0])
}

/// Skips to the next marker after its `0xFF` fill bytes.
fn next_jpeg_marker<R: io::Read>(reader: &mut R) -> Option<u8> {
    while read_byte(reader)? != 0xFF {}
    let mut marker = read_byte(reader)?;
    while marker == 0xFF {
        marker = read_byte(reader)?;
    }
    Some(marker)
}

fn is_parameterless_jpeg_marker(marker: u8) -> bool {
    (0xD0..=0xD8).contains(&marker) || marker == 0x01
}

fn is_start_of_frame(marker: u8) -> bool {
    matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
}

fn read_start_of_frame<R: io::Read>(reader: &mut R) -> Option<(i32, i32)> {
    let mut sof_buf = [0u8; 5];
    reader.read_exact(&mut sof_buf).ok()?;
    let height = i32::from(u16::from_be_bytes([sof_buf[1], sof_buf[2]]));
    let width = i32::from(u16::from_be_bytes([sof_buf[3], sof_buf[4]]));
    positive_dimensions(width, height)
}

const JPEG_APP1: u8 = 0xE1;

/// The next segment ahead of the scan data: its marker and the length of its unread payload.
fn next_jpeg_segment<R: io::Read>(reader: &mut R) -> Option<(u8, usize)> {
    loop {
        let marker = next_jpeg_marker(reader)?;
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        if is_parameterless_jpeg_marker(marker) {
            continue;
        }
        let mut len_buf = [0u8; 2];
        reader.read_exact(&mut len_buf).ok()?;
        return Some((
            marker,
            usize::from(u16::from_be_bytes(len_buf)).checked_sub(2)?,
        ));
    }
}

/// A JPEG's stored size and the orientation its EXIF segment records. It stops at the frame
/// header: `exif::Reader` would read on through the scan data of a picture with no EXIF.
fn read_jpeg_header<R: io::Read + io::Seek>(reader: &mut R) -> Option<((i32, i32), Orientation)> {
    let mut header = [0u8; 2];
    reader.read_exact(&mut header).ok()?;
    if header != [0xFF, 0xD8] {
        return None;
    }
    let mut orientation = None;
    loop {
        let (marker, length) = next_jpeg_segment(reader)?;
        if is_start_of_frame(marker) {
            let dimensions = read_start_of_frame(reader)?;
            return Some((dimensions, orientation.unwrap_or(Orientation::NoTransforms)));
        }
        if marker == JPEG_APP1 && orientation.is_none() {
            let mut segment = vec![0u8; length];
            reader.read_exact(&mut segment).ok()?;
            orientation = segment
                .strip_prefix(b"Exif\0\0")
                .and_then(|exif| read_tiff_orientation(&mut io::Cursor::new(exif)));
        } else {
            reader.seek(io::SeekFrom::Current(length as i64)).ok()?;
        }
    }
}

pub(super) fn read_jpeg_dimensions<R: io::Read + io::Seek>(reader: &mut R) -> Option<(i32, i32)> {
    read_jpeg_header(reader).map(|(dimensions, _)| dimensions)
}

pub(super) fn read_png_dimensions<R: io::Read>(reader: &mut R) -> Option<(i32, i32)> {
    let mut buf = [0u8; 24];
    reader.read_exact(&mut buf).ok()?;
    if &buf[0..8] != b"\x89PNG\r\n\x1a\n" || &buf[12..16] != b"IHDR" {
        return None;
    }
    let width = i32::try_from(u32::from_be_bytes(buf[16..20].try_into().ok()?)).ok()?;
    let height = i32::try_from(u32::from_be_bytes(buf[20..24].try_into().ok()?)).ok()?;
    positive_dimensions(width, height)
}

pub(super) fn read_gif_dimensions<R: io::Read>(reader: &mut R) -> Option<(i32, i32)> {
    let mut buf = [0u8; 10];
    reader.read_exact(&mut buf).ok()?;
    if &buf[0..6] != b"GIF87a" && &buf[0..6] != b"GIF89a" {
        return None;
    }
    let width = i32::from(u16::from_le_bytes([buf[6], buf[7]]));
    let height = i32::from(u16::from_le_bytes([buf[8], buf[9]]));
    positive_dimensions(width, height)
}

fn decoder_dimensions(decoder: &impl ImageDecoder) -> Option<(i32, i32)> {
    let (width, height) = decoder.dimensions();
    positive_dimensions(i32::try_from(width).ok()?, i32::try_from(height).ok()?)
}

fn orientation_swaps_axes(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

fn oriented((width, height): (i32, i32), orientation: Orientation) -> (i32, i32) {
    if orientation_swaps_axes(orientation) {
        (height, width)
    } else {
        (width, height)
    }
}

fn read_webp_dimensions<R: io::BufRead + io::Seek>(reader: R) -> Option<(i32, i32)> {
    let mut decoder = WebPDecoder::new(reader).ok()?;
    let dimensions = decoder_dimensions(&decoder)?;
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    Some(oriented(dimensions, orientation))
}

const TIFF_ORIENTATION_TAG: u16 = 0x0112;

/// The orientation in the first directory of a classic TIFF, which is also how a JPEG's EXIF
/// segment is laid out. It reads that directory alone: `exif::Reader` would load a whole TIFF.
fn read_tiff_orientation<R: io::Read + io::Seek>(reader: &mut R) -> Option<Orientation> {
    let mut header = [0u8; 8];
    reader.read_exact(&mut header).ok()?;
    let little_endian = match &header[..4] {
        b"II\x2a\0" => true,
        b"MM\0\x2a" => false,
        _ => return None,
    };
    let short = |bytes: [u8; 2]| {
        if little_endian {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        }
    };
    let offset = [header[4], header[5], header[6], header[7]];
    let directory = if little_endian {
        u32::from_le_bytes(offset)
    } else {
        u32::from_be_bytes(offset)
    };
    reader
        .seek(io::SeekFrom::Start(u64::from(directory)))
        .ok()?;
    let mut count = [0u8; 2];
    reader.read_exact(&mut count).ok()?;
    for _ in 0..short(count) {
        let mut entry = [0u8; 12];
        reader.read_exact(&mut entry).ok()?;
        if short([entry[0], entry[1]]) == TIFF_ORIENTATION_TAG {
            return Orientation::from_exif(u8::try_from(short([entry[8], entry[9]])).ok()?);
        }
    }
    None
}

pub(super) fn image_dimensions_with_jpeg(path: &Path) -> Option<((i32, i32), bool)> {
    if let Ok(file) = fs::File::open(path) {
        let mut reader = io::BufReader::new(file);
        if let Some((dimensions, orientation)) = read_jpeg_header(&mut reader) {
            return Some((
                oriented(dimensions, orientation),
                orientation == Orientation::NoTransforms,
            ));
        }
        let _ = reader.seek(io::SeekFrom::Start(0));
        if let Some(dimensions) = read_png_dimensions(&mut reader) {
            return Some((dimensions, false));
        }
        let _ = reader.seek(io::SeekFrom::Start(0));
        if let Some(dimensions) = read_gif_dimensions(&mut reader) {
            return Some((dimensions, false));
        }
        let _ = reader.seek(io::SeekFrom::Start(0));
        if let Some(dimensions) = read_webp_dimensions(&mut reader) {
            return Some((dimensions, false));
        }
        if let Some(dimensions) = isobmff::dimensions(&mut reader) {
            return Some((dimensions, false));
        }
    }
    let (_, width, height) = gdk_pixbuf::Pixbuf::file_info(path)?;
    let dimensions = positive_dimensions(width, height)?;
    let orientation = fs::File::open(path)
        .ok()
        .and_then(|file| read_tiff_orientation(&mut io::BufReader::new(file)))
        .unwrap_or(Orientation::NoTransforms);
    Some((oriented(dimensions, orientation), false))
}

pub(super) fn image_dimensions(path: &Path) -> Option<(i32, i32)> {
    image_dimensions_with_jpeg(path).map(|(dimensions, _)| dimensions)
}

/// The JPEG and TIFF loaders leave the turn a camera recorded to their caller.
fn upright(pixbuf: gdk_pixbuf::Pixbuf) -> gdk_pixbuf::Pixbuf {
    pixbuf.apply_embedded_orientation().unwrap_or(pixbuf)
}

pub(super) fn render_pixbuf(
    path: &Path,
    size: i32,
    dimensions: Option<(i32, i32)>,
) -> Result<Vec<u8>, String> {
    if let Some((width, height)) = dimensions
        && exceeds_decoded_frame_budget(width, height)
    {
        return Err("Image dimensions exceed the decoded frame budget".to_owned());
    }
    let pixbuf = gdk_pixbuf::Pixbuf::from_file_at_scale(path, size, size, true)
        .map_err(|error| error.to_string())?;
    upright(pixbuf)
        .save_to_bufferv("png", &[("compression", "1")])
        .map_err(|error| error.to_string())
}

pub(super) fn encode_png_thumbnail(mut image: DynamicImage, size: i32) -> Result<Vec<u8>, String> {
    let edge = u32::try_from(size).map_err(|error| error.to_string())?;
    if image.width().max(image.height()) > edge {
        image = image.thumbnail(edge, edge);
    }
    let mut png = Vec::new();
    image
        .write_with_encoder(PngEncoder::new_with_quality(
            &mut png,
            CompressionType::Fast,
            FilterType::Adaptive,
        ))
        .map_err(|error| error.to_string())?;
    Ok(png)
}

pub(super) fn render_jpeg_thumbnail(
    path: &Path,
    size: i32,
    dimensions: Option<(i32, i32)>,
) -> Option<Vec<u8>> {
    let edge = usize::try_from(size).ok().filter(|&edge| edge > 0)?;
    let (width, height) =
        dimensions.and_then(|(width, height)| positive_dimensions(width, height))?;
    if exceeds_decoded_frame_budget(width, height) {
        return None;
    }
    let width = usize::try_from(width).ok()?;
    let height = usize::try_from(height).ok()?;
    // Darkline’s patched decoder can reduce during IDCT, before allocating a full frame.
    let denom = [8, 4, 2]
        .into_iter()
        .find(|&denom| width.max(height) / denom >= edge)?;
    let file = fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length == 0 || length > FILE_SIZE_LIMIT_BYTES {
        return None;
    }
    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_strict_mode(true);
    let mut decoder = JpegDecoder::new_with_options(io::BufReader::new(file), options);
    decoder.decode_headers().ok()?;
    if decoder.dimensions()? != (width, height)
        || decoder.input_colorspace() != Some(ColorSpace::YCbCr)
        || decoder.exif().is_some()
        || decoder.icc_profile().is_some()
        || !decoder.set_scale_denom(denom)
    {
        return None;
    }
    let (out_width, out_height) = decoder.output_dimensions()?;
    let output_bytes = decoder.output_buffer_size()?;
    let scratch_bytes = decoder.scaled_coefficients_len(denom)?;
    if output_bytes.checked_add(scratch_bytes)? as u64 > FILE_SIZE_LIMIT_BYTES {
        return None;
    }
    let pixels = decoder.decode().ok()?;
    let image = DynamicImage::ImageRgb8(RgbImage::from_raw(
        u32::try_from(out_width).ok()?,
        u32::try_from(out_height).ok()?,
        pixels,
    )?);
    encode_png_thumbnail(image, size).ok()
}

pub(super) fn render_webp(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut decoder =
        WebPDecoder::new(io::BufReader::new(file)).map_err(|error| error.to_string())?;
    if decoder_dimensions(&decoder)
        .is_none_or(|(width, height)| exceeds_decoded_frame_budget(width, height))
    {
        return Err("WebP dimensions exceed the decoded frame budget".to_owned());
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(|error| error.to_string())?;
    image.apply_orientation(orientation);
    encode_png_thumbnail(image, size)
}

fn render_gif(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut reader = io::BufReader::new(file);
    let Some((width, height)) = read_gif_dimensions(&mut reader) else {
        return Err("Not a GIF image".to_owned());
    };
    if exceeds_decoded_frame_budget(width, height) {
        return Err("GIF dimensions exceed the decoded frame budget".to_owned());
    }
    reader
        .seek(io::SeekFrom::Start(0))
        .map_err(|error| error.to_string())?;
    let mut decoder = GifDecoder::new(reader).map_err(|error| error.to_string())?;
    decoder
        .set_limits(Limits::default())
        .map_err(|error| error.to_string())?;
    let mut frames = decoder.into_frames();
    let frame = frames
        .next()
        .ok_or("The GIF has no image")?
        .map_err(|error| error.to_string())?;
    encode_png_thumbnail(DynamicImage::ImageRgba8(frame.into_buffer()), size)
}

pub(super) fn render_raw(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    render_raster(path, size, image_dimensions(path))
}

pub(super) fn render_raster(
    path: &Path,
    size: i32,
    dimensions: Option<(i32, i32)>,
) -> Result<Vec<u8>, String> {
    // No decoder can render an empty file; skip spawning the external fallbacks for it.
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() == 0) {
        return Err("The image file is empty".to_owned());
    }
    let Some((width, height)) =
        dimensions.and_then(|(width, height)| positive_dimensions(width, height))
    else {
        return render_imagemagick(path, size).or_else(|_| render_dcraw(path, size));
    };
    if exceeds_decoded_frame_budget(width, height) {
        return render_oversized(path, size)
            .ok_or_else(|| "Image dimensions exceed the decoded frame budget".to_owned());
    }
    // Preserve small sources so the preview can bound upscaling by their native dimensions.
    let edge = size.min(width.max(height));
    // The built-in decoders go first so WebP and GIF never depend on system pixbuf loaders.
    render_webp(path, edge)
        .or_else(|_| render_gif(path, edge))
        .or_else(|_| render_pixbuf(path, edge, dimensions))
        .or_else(|_| render_imagemagick(path, size))
        .or_else(|_| render_dcraw(path, size))
}

pub(super) fn render_camera_raw(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    let dimensions = image_dimensions(path);
    if let Some((width, height)) = dimensions
        && exceeds_decoded_frame_budget(width, height)
    {
        return read_exif_thumbnail(path, size)
            .or_else(|| render_dcraw(path, size).ok())
            .ok_or_else(|| "Image dimensions exceed the decoded frame budget".to_owned());
    }
    // Prefer the camera JPEG so ImageMagick does not demosaic.
    render_dcraw(path, size)
        .or_else(|_| render_pixbuf(path, size, dimensions))
        .or_else(|_| render_imagemagick(path, size))
}

pub(super) fn render_camera_raw_preview(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    let dimensions = image_dimensions(path);
    let pixbuf_sees_thumbnail = dimensions.is_some_and(|(width, height)| width.max(height) < size);
    if !pixbuf_sees_thumbnail {
        return render_camera_raw(path, size);
    }
    render_dcraw(path, size)
        .or_else(|_| render_imagemagick(path, size))
        .or_else(|_| render_pixbuf(path, size, dimensions))
}

pub(super) fn render_oversized(path: &Path, size: i32) -> Option<Vec<u8>> {
    let thumbnail = read_exif_thumbnail(path, size);
    let covers_size = thumbnail
        .as_deref()
        .and_then(|png| read_png_dimensions(&mut io::Cursor::new(png)))
        .is_some_and(|(width, height)| width.max(height) >= size);
    if covers_size {
        return thumbnail;
    }
    render_reduced_jpeg(path, size).or(thumbnail)
}

fn render_reduced_jpeg(path: &Path, size: i32) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    read_jpeg_dimensions(&mut io::BufReader::new(file))?;
    render_imagemagick(path, size).ok()
}

pub(super) fn read_exif_thumbnail(path: &Path, size: i32) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut reader = io::BufReader::new(file);
    let exif = exif::Reader::new()
        .continue_on_error(true)
        .read_from_container(&mut reader)
        .or_else(|error| error.distill_partial_result(|_| {}))
        .ok()?;
    let offset = exif
        .get_field(exif::Tag::JPEGInterchangeFormat, exif::In::THUMBNAIL)
        .and_then(|field| field.value.get_uint(0))? as usize;
    let len = exif
        .get_field(exif::Tag::JPEGInterchangeFormatLength, exif::In::THUMBNAIL)
        .and_then(|field| field.value.get_uint(0))? as usize;
    let end = offset.checked_add(len)?;
    let data = exif.buf().get(offset..end)?;
    scale_embedded_thumbnail(data, size).ok()
}

// `[0]` reads only the first image: an animation's first frame, a PSD's merged composite.
// It cannot depend on the extension: the browser worker's `/proc/self/fd/N` input has none.
fn imagemagick_input(path: &Path) -> std::ffi::OsString {
    let mut input = path.as_os_str().to_os_string();
    input.push("[0]");
    input
}

pub(super) fn render_imagemagick(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    for executable in ["magick", "convert"] {
        let output = bounded_output(
            Command::new(executable)
                .args(["-limit", "area"])
                .arg(MAX_DECODED_PIXELS.to_string())
                .args(["-limit", "disk", "0", "-define"])
                .arg(format!("jpeg:size={size}x{size}"))
                .arg(imagemagick_input(path))
                .args(["-auto-orient", "-thumbnail"])
                .arg(format!("{size}x{size}>"))
                .arg("png:-"),
            MAX_OUTPUT_BYTES,
        );
        // `convert` is only ImageMagick 6's name for the same tool: try it when `magick` is missing.
        if output
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
        {
            continue;
        }
        return successful_stdout(output)
            .ok_or_else(|| "ImageMagick could not render the image".to_owned());
    }
    Err("No RAW image renderer succeeded".to_owned())
}

// LibRaw's dcraw_emu does not support `-e`; `-c` is a threshold, not stdout.
pub(super) fn render_dcraw(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    let classic = bounded_output(
        Command::new("dcraw").args(["-e", "-c"]).arg(path),
        MAX_OUTPUT_BYTES,
    );
    if let Some(png) =
        successful_stdout(classic).and_then(|stdout| scale_embedded_thumbnail(&stdout, size).ok())
    {
        return Ok(png);
    }
    render_simple_dcraw(path, size)
}

pub(super) fn render_simple_dcraw(path: &Path, size: i32) -> Result<Vec<u8>, String> {
    use std::os::unix::fs::symlink;

    // Writes `<file>.thumb.jpg` next to the input, which is a read-only bind.
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let staging = directory.path().join("raw-thumb");
    symlink(path, &staging).map_err(|error| error.to_string())?;
    let status = Command::new("simple_dcraw")
        .arg("-e")
        .arg(&staging)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err("simple_dcraw failed".to_owned());
    }
    for thumb in ["raw-thumb.thumb.jpg", "raw-thumb.thumb.ppm"] {
        let Ok(file) = fs::File::open(directory.path().join(thumb)) else {
            continue;
        };
        let Ok(data) = read_limited(file, MAX_OUTPUT_BYTES) else {
            continue;
        };
        if data.is_empty() {
            continue;
        }
        if let Ok(png) = scale_embedded_thumbnail(&data, size) {
            return Ok(png);
        }
    }
    Err("simple_dcraw produced no thumbnail".to_owned())
}

pub(super) fn scale_embedded_thumbnail(data: &[u8], size: i32) -> Result<Vec<u8>, String> {
    let dimensions = read_jpeg_dimensions(&mut io::Cursor::new(data))
        .or_else(|| read_png_dimensions(&mut io::Cursor::new(data)))
        .or_else(|| read_gif_dimensions(&mut io::Cursor::new(data)));
    if dimensions.is_some_and(|(width, height)| exceeds_decoded_frame_budget(width, height)) {
        return Err("Embedded thumbnail exceeds the decoded frame budget".to_owned());
    }
    scale_embedded_thumbnail_pixbuf(data, size).or_else(|_| render_imagemagick_bytes(data, size))
}

fn scale_embedded_thumbnail_pixbuf(data: &[u8], size: i32) -> Result<Vec<u8>, String> {
    let loader = gdk_pixbuf::PixbufLoader::new();
    loader
        .write(data)
        .and_then(|()| loader.close())
        .map_err(|error| error.to_string())?;
    let pixbuf = loader
        .pixbuf()
        .ok_or_else(|| "Unable to decode embedded thumbnail".to_owned())?;
    let pixbuf = upright(pixbuf);
    let width = pixbuf.width().max(1);
    let height = pixbuf.height().max(1);
    let scale = (f64::from(size) / f64::from(width))
        .min(f64::from(size) / f64::from(height))
        .min(1.0);
    let target_width = (f64::from(width) * scale).round().max(1.0) as i32;
    let target_height = (f64::from(height) * scale).round().max(1.0) as i32;
    let pixbuf = if target_width == width && target_height == height {
        pixbuf
    } else {
        pixbuf
            .scale_simple(
                target_width,
                target_height,
                gdk_pixbuf::InterpType::Bilinear,
            )
            .ok_or_else(|| "Unable to scale embedded thumbnail".to_owned())?
    };
    pixbuf
        .save_to_bufferv("png", &[("compression", "1")])
        .map_err(|error| error.to_string())
}

fn render_imagemagick_bytes(data: &[u8], size: i32) -> Result<Vec<u8>, String> {
    use std::io::Write;
    if data.len() as u64 > MAX_OUTPUT_BYTES {
        return Err("Embedded thumbnail exceeds the input budget".to_owned());
    }
    let mut input = tempfile::NamedTempFile::new().map_err(|error| error.to_string())?;
    input.write_all(data).map_err(|error| error.to_string())?;
    render_imagemagick(input.path(), size)
}

#[cfg(test)]
mod tests;

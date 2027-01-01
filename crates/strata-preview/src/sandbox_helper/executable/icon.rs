// SPDX-License-Identifier: MIT
//! A program's icon: the first `RT_GROUP_ICON`, which is the one Windows shows.

use std::io::{Cursor, Read, Seek};

use image::{DynamicImage, ImageFormat, ImageReader, Limits};

use super::{
    super::raster::encode_png_thumbnail,
    pe::{PortableExecutable, u16_at, u32_at},
};

const RT_ICON: u32 = 3;
const RT_GROUP_ICON: u32 = 14;
const GROUP_ENTRY_BYTES: usize = 14;
const MAX_ICON_EDGE: u32 = 1024;
const MAX_CANDIDATES: usize = 32;
/// The largest icon Windows draws, and the thumbnail limit.
const RENDERED_EDGE: i32 = 256;
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

struct Candidate {
    edge: u16,
    bits_per_pixel: u16,
    id: u16,
}

fn candidate(entry: &[u8]) -> Option<Candidate> {
    // A stored width of 0 means 256.
    let edge = match *entry.first()? {
        0 => 256,
        width => u16::from(width),
    };
    Some(Candidate {
        edge,
        bits_per_pixel: u16_at(entry, 6)?,
        id: u16_at(entry, 12)?,
    })
}

/// The group's images, the largest and most colorful first.
fn candidates(group: &[u8]) -> Vec<Candidate> {
    let count = u16_at(group, 4).map_or(0, usize::from);
    let mut candidates: Vec<_> = group
        .get(6..)
        .unwrap_or_default()
        .as_chunks::<GROUP_ENTRY_BYTES>()
        .0
        .iter()
        .take(count)
        .filter_map(|entry| candidate(entry))
        .collect();
    candidates.sort_by_key(|icon| std::cmp::Reverse((icon.edge, icon.bits_per_pixel)));
    candidates.truncate(MAX_CANDIDATES);
    candidates
}

/// Puts the `.ico` header back that a resource's bitmap is stored without.
fn icon_file(bitmap: &[u8]) -> Option<Vec<u8>> {
    let stored_edge = |edge: u32| u8::try_from(edge).unwrap_or(0);
    let width = u32_at(bitmap, 4)?;
    // The bitmap's height counts its transparency mask as well.
    let height = u32_at(bitmap, 8)? / 2;
    let mut file = vec![0, 0, 1, 0, 1, 0, stored_edge(width), stored_edge(height)];
    file.extend([0, 0, 1, 0, 32, 0]);
    file.extend(u32::try_from(bitmap.len()).ok()?.to_le_bytes());
    file.extend(22_u32.to_le_bytes());
    file.extend(bitmap);
    Some(file)
}

fn decode(bytes: Vec<u8>) -> Option<DynamicImage> {
    let (bytes, format) = if bytes.starts_with(PNG_SIGNATURE) {
        (bytes, ImageFormat::Png)
    } else {
        (icon_file(&bytes)?, ImageFormat::Ico)
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_ICON_EDGE);
    limits.max_image_height = Some(MAX_ICON_EDGE);
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let image = reader.decode().ok()?.into_rgba8();
    let visible = image.pixels().any(|pixel| pixel.0[3] != 0);
    visible.then_some(DynamicImage::ImageRgba8(image))
}

pub(super) fn render<R: Read + Seek>(
    executable: &mut PortableExecutable<R>,
) -> Result<Vec<u8>, String> {
    let group = executable
        .resource(RT_GROUP_ICON, None)
        .ok_or("The program has no icon")?;
    let icon = candidates(&group)
        .into_iter()
        .find_map(|icon| decode(executable.resource(RT_ICON, Some(u32::from(icon.id)))?))
        .ok_or("No usable icon inside the program")?;
    encode_png_thumbnail(icon, RENDERED_EDGE)
}

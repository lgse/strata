// SPDX-License-Identifier: MIT

use super::{MAGIC, PATH_KEY, TOC_MAGIC, VOLUME_PATH_KEY};

pub(super) const DATA_START: u32 = 0x30;

/// Builds a Finder alias file with a single TOC holding the target path and volume path.
pub fn finder_alias_bytes(volume_path: &str, components: &[&str]) -> Vec<u8> {
    let mut data = vec![0; 4];
    let mut push = |kind: u32, payload: &[u8]| {
        let offset = data.len() as u32;
        data.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        data.extend_from_slice(&kind.to_le_bytes());
        data.extend_from_slice(payload);
        while !data.len().is_multiple_of(4) {
            data.push(0);
        }
        offset
    };

    let volume_offset = push(0x0101, volume_path.as_bytes());
    let component_offsets: Vec<u32> = components
        .iter()
        .map(|component| push(0x0101, component.as_bytes()))
        .collect();
    let array_payload: Vec<u8> = component_offsets
        .iter()
        .flat_map(|offset| offset.to_le_bytes())
        .collect();
    let array_offset = push(0x0601, &array_payload);

    let toc_offset = data.len() as u32;
    let entries = [(PATH_KEY, array_offset), (VOLUME_PATH_KEY, volume_offset)];
    data.extend_from_slice(&(12 + (entries.len() as u32) * 12).to_le_bytes());
    data.extend_from_slice(&TOC_MAGIC.to_le_bytes());
    data.extend_from_slice(&1u32.to_le_bytes());
    data.extend_from_slice(&0u32.to_le_bytes());
    data.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for (key, value) in entries {
        data.extend_from_slice(&key.to_le_bytes());
        data.extend_from_slice(&value.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
    }
    data[..4].copy_from_slice(&toc_offset.to_le_bytes());

    let mut bytes = vec![0; DATA_START as usize];
    bytes[..MAGIC.len()].copy_from_slice(MAGIC);
    bytes[16..20].copy_from_slice(&DATA_START.to_le_bytes());
    bytes[20..24].copy_from_slice(&DATA_START.to_le_bytes());
    bytes[24..28].copy_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    bytes
}

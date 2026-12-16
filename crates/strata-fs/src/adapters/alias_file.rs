// SPDX-License-Identifier: MIT

//! Finder alias files, whose data fork is an Apple bookmark.
//!
//! A bookmark file starts with the 16-byte `book....mark` magic, followed by
//! the offset and length of the data section. Every bookmark offset is relative
//! to the start of that data section.

#[cfg(any(test, feature = "test-support"))]
pub(super) mod fixture;
#[cfg(test)]
mod tests;

use std::{
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};

use unicode_normalization::UnicodeNormalization;

use super::MountTable;

/// Aliases can embed the target's icon; anything larger is not read.
const MAX_ALIAS_BYTES: u64 = 1024 * 1024;
const MAX_COMPONENTS: usize = 256;
const MAX_STRING_BYTES: usize = 4096;
const MIN_HEADER_BYTES: usize = 28;

const MAGIC: &[u8; 16] = b"book\0\0\0\0mark\0\0\0\0";
const TOC_MAGIC: u32 = 0xffff_fffe;
const TYPE_MASK: u32 = 0xffff_ff00;
const STRING_TYPE: u32 = 0x0100;
const ARRAY_TYPE: u32 = 0x0600;
const PATH_KEY: u32 = 0x1004;
const VOLUME_PATH_KEY: u32 = 0x2002;

#[derive(Debug, Eq, PartialEq)]
pub enum AliasTarget {
    NotAlias,
    Folder(PathBuf),
    File(PathBuf),
    Broken,
}

#[derive(Debug, Eq, PartialEq)]
struct Bookmark {
    volume_path: String,
    components: Vec<String>,
}

/// Resolves a Finder alias to its target under the local root of the share it lives on.
pub fn resolve_alias(path: &Path) -> AliasTarget {
    let Some(bytes) = read_alias(path) else {
        return AliasTarget::NotAlias;
    };
    match parse_bookmark(&bytes).and_then(|bookmark| local_target(path, &bookmark)) {
        Some(target) if target.is_dir() => AliasTarget::Folder(target),
        Some(target) if target.is_file() => AliasTarget::File(target),
        _ => AliasTarget::Broken,
    }
}

fn read_alias(path: &Path) -> Option<Vec<u8>> {
    // Checked before opening: opening a FIFO blocks until a writer appears.
    let metadata = std::fs::metadata(path).ok()?;
    if !metadata.is_file() || metadata.len() >= MAX_ALIAS_BYTES {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let mut magic = [0; MAGIC.len()];
    file.read_exact(&mut magic).ok()?;
    if magic != *MAGIC {
        return None;
    }
    let mut bytes = magic.to_vec();
    file.take(MAX_ALIAS_BYTES - MAGIC.len() as u64)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

fn local_target(alias: &Path, bookmark: &Bookmark) -> Option<PathBuf> {
    let volume = Path::new(&bookmark.volume_path);
    let volume_name = volume.file_name()?.to_string_lossy().into_owned();
    let root = local_root(alias, &volume_name)?;
    let components = strip_volume_components(&bookmark.components, volume);
    let mut target = root;
    for component in components {
        if component.is_empty() || component == "." || component == ".." || component.contains('/')
        {
            return None;
        }
        target = existing_child(&target, component);
    }
    target.exists().then_some(target)
}

/// Finder records names decomposed (NFD); the share may store them composed.
fn existing_child(folder: &Path, name: &str) -> PathBuf {
    let exact = folder.join(name);
    if exact.exists() {
        return exact;
    }
    let composed = folder.join(name.nfc().collect::<String>());
    if composed.exists() { composed } else { exact }
}

/// Picks the folder that stands in for the bookmark's volume on this machine.
fn local_root(alias: &Path, volume_name: &str) -> Option<PathBuf> {
    let mount = MountTable::current()
        .mount_for(alias)
        .map(|mount| mount.mount_point);
    let parent = alias.parent()?;
    let in_mount = |ancestor: &&Path| {
        mount
            .as_deref()
            .is_none_or(|mount| ancestor.starts_with(mount))
    };
    // gvfs mounts every SMB share below its FUSE root, not at it.
    if let Some(share) = parent
        .ancestors()
        .filter(in_mount)
        .find(|ancestor| smb_share_is(ancestor, volume_name))
    {
        return Some(share.to_path_buf());
    }
    let named = |path: &Path| {
        path.file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(volume_name))
    };
    if mount.as_deref().is_some_and(named) {
        return mount;
    }
    let ancestor = parent
        .ancestors()
        .filter(in_mount)
        .filter(|ancestor| named(ancestor))
        .last()
        .map(Path::to_path_buf);
    ancestor.or(mount)
}

fn smb_share_is(path: &Path, volume_name: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(smb_share_name)
        .is_some_and(|share| share.eq_ignore_ascii_case(volume_name))
}

/// Returns the percent-decoded `share=` value of a gvfs `smb-share:` name.
fn smb_share_name(name: &str) -> Option<String> {
    name.strip_prefix("smb-share:")?
        .split(',')
        .find_map(|field| field.strip_prefix("share="))
        .map(percent_decode)
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escape = (bytes[index] == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .filter(|hex| hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escape {
            Some(byte) => {
                decoded.push(byte);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn strip_volume_components<'a>(components: &'a [String], volume: &Path) -> &'a [String] {
    let volume: Vec<String> = volume
        .components()
        .filter_map(|component| match component {
            Component::Normal(part) => part.to_str().map(str::to_owned),
            _ => None,
        })
        .collect();
    if components.len() >= volume.len()
        && components
            .iter()
            .zip(&volume)
            .all(|(component, part)| component == part)
    {
        &components[volume.len()..]
    } else {
        components
    }
}

fn data_section(bytes: &[u8]) -> Option<&[u8]> {
    if !bytes.starts_with(MAGIC) {
        return None;
    }
    let start = read_u32(bytes, 16)? as usize;
    if read_u32(bytes, 20)? as usize != start || start < MIN_HEADER_BYTES {
        return None;
    }
    let length = read_u32(bytes, 24)? as usize;
    let end = start.checked_add(length)?;
    (end <= bytes.len()).then(|| &bytes[start..end])
}

fn parse_bookmark(bytes: &[u8]) -> Option<Bookmark> {
    let data = data_section(bytes)?;
    let mut toc_offset = read_u32(data, 0)?;
    let mut components = None;
    let mut volume_path = None;
    let mut visited = 0;
    while toc_offset != 0 {
        visited += 1;
        if visited > data.len() / 20 + 1 {
            return None;
        }
        let base = toc_offset as usize;
        let toc_size = read_u32(data, base)? as usize;
        if read_u32(data, base.checked_add(4)?)? != TOC_MAGIC {
            break;
        }
        if toc_size < 12 {
            return None;
        }
        let next = read_u32(data, base.checked_add(12)?)?;
        let count = read_u32(data, base.checked_add(16)?)? as usize;
        let entries_start = base.checked_add(20)?;
        let entries_end = entries_start.checked_add(count.checked_mul(12)?)?;
        let toc_end = base.checked_add(8)?.checked_add(toc_size)?;
        if toc_end > data.len() || entries_end > toc_end {
            return None;
        }
        for index in 0..count {
            let entry = entries_start + index * 12;
            let key = read_u32(data, entry)?;
            if key & 0x8000_0000 != 0 {
                continue;
            }
            let value = read_u32(data, entry.checked_add(4)?)?;
            match key {
                PATH_KEY if components.is_none() => {
                    components = Some(string_array(data, value)?);
                }
                VOLUME_PATH_KEY if volume_path.is_none() => {
                    volume_path = Some(path_item(data, value)?);
                }
                _ => {}
            }
        }
        toc_offset = next;
    }
    Some(Bookmark {
        volume_path: volume_path?,
        components: components?,
    })
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    Some(u32::from_le_bytes(bytes.get(at..end)?.try_into().ok()?))
}

fn item(data: &[u8], offset: u32) -> Option<(u32, &[u8])> {
    let start = offset as usize;
    let length = read_u32(data, start)? as usize;
    let kind = read_u32(data, start.checked_add(4)?)?;
    let content = start.checked_add(8)?;
    let end = content.checked_add(length)?;
    (end <= data.len()).then(|| (kind, &data[content..end]))
}

fn string_from(data: &[u8]) -> Option<String> {
    if data.len() > MAX_STRING_BYTES {
        return None;
    }
    std::str::from_utf8(data).ok().map(str::to_owned)
}

fn string_item(data: &[u8], offset: u32) -> Option<String> {
    let (kind, content) = item(data, offset)?;
    if kind & TYPE_MASK != STRING_TYPE {
        return None;
    }
    string_from(content)
}

fn string_array(data: &[u8], offset: u32) -> Option<Vec<String>> {
    let (kind, content) = item(data, offset)?;
    if kind & TYPE_MASK != ARRAY_TYPE {
        return None;
    }
    string_array_data(data, content)
}

fn string_array_data(data: &[u8], content: &[u8]) -> Option<Vec<String>> {
    let count = content.len() / 4;
    if !content.len().is_multiple_of(4) || count > MAX_COMPONENTS {
        return None;
    }
    let mut components = Vec::with_capacity(count);
    for index in 0..count {
        let offset = read_u32(content, index * 4)?;
        components.push(string_item(data, offset)?);
    }
    Some(components)
}

fn path_item(data: &[u8], offset: u32) -> Option<String> {
    let (kind, content) = item(data, offset)?;
    match kind & TYPE_MASK {
        STRING_TYPE => string_from(content),
        ARRAY_TYPE => {
            let components = string_array_data(data, content)?;
            let mut path = components.join("/");
            if !path.starts_with('/') {
                path.insert(0, '/');
            }
            Some(path)
        }
        _ => None,
    }
}

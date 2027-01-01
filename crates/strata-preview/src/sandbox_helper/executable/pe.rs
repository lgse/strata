// SPDX-License-Identifier: MIT
//! Bounded reads of a Portable Executable's headers and resource tree.

use std::io::{Read, Seek, SeekFrom};

const SECTION_HEADER_BYTES: usize = 40;
/// Windows itself loads no image with more sections.
const MAX_SECTIONS: u16 = 96;
const MAX_RESOURCE_ENTRIES: u64 = 4096;
const MAX_RESOURCE_BYTES: u64 = 4 * 1024 * 1024;
const SUBDIRECTORY: u32 = 0x8000_0000;

const RESOURCE_DIRECTORY: usize = 2;
const DEBUG_DIRECTORY: usize = 6;
const DEBUG_ENTRY_BYTES: usize = 28;
const MAX_DEBUG_ENTRIES: u64 = 64;
const DEBUG_TYPE_REPRO: u32 = 16;

pub(super) fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    let field = bytes.get(offset..offset.checked_add(2)?)?;
    Some(u16::from_le_bytes(field.try_into().ok()?))
}

pub(super) fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    let field = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(field.try_into().ok()?))
}

struct Section {
    address: u32,
    file_offset: u32,
    file_size: u32,
}

#[derive(Clone, Copy, Default)]
struct Span {
    address: u32,
    size: u32,
}

struct ResourceEntry {
    id: u32,
    target: u32,
}

pub(super) struct PortableExecutable<R> {
    reader: R,
    pub(super) machine: u16,
    pub(super) timestamp: u32,
    pub(super) dll: bool,
    pub(super) pe32_plus: bool,
    pub(super) subsystem: u16,
    sections: Vec<Section>,
    resources: Span,
    debug: Span,
}

fn read_at(reader: &mut (impl Read + Seek), offset: u64, length: u64) -> Option<Vec<u8>> {
    reader.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    reader.take(length).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 == length).then_some(bytes)
}

fn data_directory(optional: &[u8], pe32_plus: bool, index: usize) -> Span {
    let count_offset = if pe32_plus { 108 } else { 92 };
    let present = u32_at(optional, count_offset).is_some_and(|count| index < count as usize);
    let entry = count_offset + 4 + index * 8;
    u32_at(optional, entry)
        .zip(u32_at(optional, entry + 4))
        .filter(|_| present)
        .map(|(address, size)| Span { address, size })
        .unwrap_or_default()
}

fn section(header: &[u8], page_aligned: bool) -> Option<Section> {
    let file_offset = u32_at(header, 20)?;
    Some(Section {
        address: u32_at(header, 12)?,
        file_size: u32_at(header, 16)?,
        // The loader ignores the low bits here, and some packers leave them set.
        file_offset: if page_aligned {
            file_offset & !0x1ff
        } else {
            file_offset
        },
    })
}

impl<R: Read + Seek> PortableExecutable<R> {
    pub(super) fn open(mut reader: R) -> Option<Self> {
        let dos = read_at(&mut reader, 0, 64)?;
        if !dos.starts_with(b"MZ") {
            return None;
        }
        let start = u64::from(u32_at(&dos, 0x3c)?);
        let file = read_at(&mut reader, start, 24)?;
        if !file.starts_with(b"PE\0\0") {
            return None;
        }
        let optional_bytes = u64::from(u16_at(&file, 20)?);
        let optional = read_at(&mut reader, start + 24, optional_bytes)?;
        let pe32_plus = match u16_at(&optional, 0)? {
            0x10b => false,
            0x20b => true,
            _ => return None,
        };
        let page_aligned = u32_at(&optional, 32)? >= 0x1000;
        let section_count = u16_at(&file, 6)?.min(MAX_SECTIONS);
        let sections = read_at(
            &mut reader,
            start + 24 + optional_bytes,
            u64::from(section_count) * SECTION_HEADER_BYTES as u64,
        )?;
        Some(Self {
            machine: u16_at(&file, 4)?,
            timestamp: u32_at(&file, 8)?,
            dll: u16_at(&file, 22)? & 0x2000 != 0,
            pe32_plus,
            subsystem: u16_at(&optional, 68)?,
            sections: sections
                .as_chunks::<SECTION_HEADER_BYTES>()
                .0
                .iter()
                .filter_map(|header| section(header, page_aligned))
                .collect(),
            resources: data_directory(&optional, pe32_plus, RESOURCE_DIRECTORY),
            debug: data_directory(&optional, pe32_plus, DEBUG_DIRECTORY),
            reader,
        })
    }

    fn read_address(&mut self, address: u32, length: u64) -> Option<Vec<u8>> {
        let offset = self.sections.iter().find_map(|section| {
            let inside = u64::from(address.checked_sub(section.address)?);
            (inside + length <= u64::from(section.file_size))
                .then(|| u64::from(section.file_offset) + inside)
        })?;
        read_at(&mut self.reader, offset, length)
    }

    fn resource_directory(&mut self, offset: u32) -> Option<Vec<ResourceEntry>> {
        let address = self.resources.address.checked_add(offset)?;
        let header = self.read_address(address, 16)?;
        let count = u64::from(u16_at(&header, 12)?) + u64::from(u16_at(&header, 14)?);
        let entries = self.read_address(
            address.checked_add(16)?,
            count.min(MAX_RESOURCE_ENTRIES) * 8,
        )?;
        entries
            .as_chunks::<8>()
            .0
            .iter()
            .map(|entry| {
                Some(ResourceEntry {
                    id: u32_at(entry, 0)?,
                    target: u32_at(entry, 4)?,
                })
            })
            .collect()
    }

    /// The offset `id` leads to below `directory`, or the first entry's without an id.
    fn descend(&mut self, directory: u32, id: Option<u32>) -> Option<u32> {
        self.resource_directory(directory)?
            .into_iter()
            .find(|entry| id.is_none_or(|id| entry.id == id))
            .map(|entry| entry.target)
    }

    /// The `kind` resource named `id`, or the first of its kind, in its first language.
    pub(super) fn resource(&mut self, kind: u32, id: Option<u32>) -> Option<Vec<u8>> {
        if self.resources.address == 0 {
            return None;
        }
        let names = self.descend(0, Some(kind))?;
        let languages = self.descend(names.checked_sub(SUBDIRECTORY)?, id)?;
        let leaf = self.descend(languages.checked_sub(SUBDIRECTORY)?, None)?;
        let entry = self.read_address(self.resources.address.checked_add(leaf)?, 16)?;
        let size = u64::from(u32_at(&entry, 4)?);
        if size > MAX_RESOURCE_BYTES {
            return None;
        }
        self.read_address(u32_at(&entry, 0)?, size)
    }

    pub(super) fn is_reproducible(&mut self) -> bool {
        let entries =
            (u64::from(self.debug.size) / DEBUG_ENTRY_BYTES as u64).min(MAX_DEBUG_ENTRIES);
        self.read_address(self.debug.address, entries * DEBUG_ENTRY_BYTES as u64)
            .is_some_and(|debug| {
                debug
                    .as_chunks::<DEBUG_ENTRY_BYTES>()
                    .0
                    .iter()
                    .any(|entry| u32_at(entry, 12) == Some(DEBUG_TYPE_REPRO))
            })
    }
}

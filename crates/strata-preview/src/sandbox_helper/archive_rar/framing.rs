// SPDX-License-Identifier: MIT

//! Structural framing validation for RAR 1.5–4.x and RAR 5.0 containers.
//!
//! UnRAR's DLL API opens archives with `EnableBroken = true` and maps premature
//! header EOF to `ERAR_END_ARCHIVE` instead of `ERAR_BAD_DATA`. Stepping a
//! single-pass framing cursor alongside `RARReadHeaderEx` verifies block bounds,
//! header CRCs, and terminators without patching vendored UnRAR or double-scanning.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

use super::INVALID_ARCHIVE;
use crate::rar_extraction::Failure;

const RAR5_SIGNATURE: &[u8; 8] = b"Rar!\x1a\x07\x01\x00";
const RAR4_SIGNATURE: &[u8; 7] = b"Rar!\x1a\x07\x00";
const RAR14_SIGNATURE: &[u8; 4] = b"RE~^";
const RAR_PREFIX: &[u8; 6] = b"Rar!\x1a\x07";

// Matches UnRAR's MAXSFXSIZE (rardefs.hpp) and MAX_HEADER_SIZE_RAR5 (archive.hpp).
const MAX_SFX_SIZE: u64 = 0x20_0000;
const SFX_SCAN_CHUNK: usize = 64 * 1024;
const RAR5_MIN_HEADER_SIZE: usize = 7;
const MAX_RAR5_HEADER_SIZE: usize = 0x20_0000 + RAR5_MIN_HEADER_SIZE;

const RAR5_HEAD_MAIN: u64 = 0x01;
const RAR5_HEAD_FILE: u64 = 0x02;
const RAR5_HEAD_CRYPT: u64 = 0x04;
const RAR5_HEAD_ENDARC: u64 = 0x05;
const RAR5_HFL_EXTRA: u64 = 0x0001;
const RAR5_HFL_DATA: u64 = 0x0002;
// Every encrypted RAR5 header has a 16-byte IV plus at least one 16-byte AES block;
// a valid encrypted-header RAR5 archive needs at least HEAD_MAIN and HEAD_ENDARC.
const RAR5_MIN_ENCRYPTED_ARCHIVE_TAIL: u64 = 2 * (16 + 16);

const RAR4_MIN_HEADER_SIZE: usize = 7;
const RAR4_MAIN_HEADER_SIZE: usize = 13;
const RAR4_FILE_HEADER_SIZE: usize = 32;
const RAR4_HEAD_MAIN: u8 = 0x73;
const RAR4_HEAD_FILE: u8 = 0x74;
const RAR4_HEAD_CMT: u8 = 0x75;
const RAR4_HEAD_AV: u8 = 0x76;
const RAR4_HEAD_OLDSERVICE: u8 = 0x77;
const RAR4_HEAD_PROTECT: u8 = 0x78;
const RAR4_HEAD_SIGN: u8 = 0x79;
const RAR4_HEAD_SERVICE: u8 = 0x7a;
const RAR4_HEAD_ENDARC: u8 = 0x7b;
const RAR4_UO_SUBTYPE: u16 = 0x0101;
const RAR4_MHD_COMMENT: u16 = 0x0002;
const RAR4_MHD_PASSWORD: u16 = 0x0080;
const RAR4_LHD_COMMENT: u16 = 0x0008;
const RAR4_LHD_LARGE: u16 = 0x0100;
const RAR4_LONG_BLOCK: u16 = 0x8000;
const RAR4_EARC_REVSPACE: u16 = 0x0004;
// Encrypted RAR 3.x/4.x headers start with an 8-byte salt plus at least one 16-byte AES block.
const RAR4_MIN_ENCRYPTED_BLOCK: u64 = 8 + 16;

#[derive(Clone, Copy)]
enum RarFormat {
    Rar5,
    Rar4,
    Rar14,
}

#[derive(Clone, Copy)]
struct Signature {
    format: RarFormat,
    data_offset: u64,
}

struct Rar5Block {
    head_type: u64,
    next_offset: u64,
}

struct Rar4Block {
    head_type: u8,
    flags: u16,
    next_offset: u64,
}

enum CursorState {
    /// Used for RAR 1.4, encrypted-header archives (after validating the
    /// unencrypted opening header), or files UnRAR itself should report open errors for.
    Passthrough,
    Rar5 {
        file: File,
        file_len: u64,
        offset: u64,
        ended: bool,
    },
    Rar4 {
        file: File,
        file_len: u64,
        offset: u64,
        saw_member: bool,
        ended: bool,
    },
}

pub(super) struct FramingCursor(CursorState);

impl FramingCursor {
    /// Validates the RAR signature and opening header (`HEAD_MAIN` / `HEAD_CRYPT`)
    /// before UnRAR opens the archive with `EnableBroken = true`.
    pub(super) fn open(path: &Path) -> Result<Self, Failure> {
        let Ok(mut file) = File::open(path) else {
            return Ok(Self(CursorState::Passthrough));
        };
        let Ok(metadata) = file.metadata() else {
            return Ok(Self(CursorState::Passthrough));
        };
        let file_len = metadata.len();
        let state =
            open_cursor(&mut file, file_len).map_err(|()| Failure::from(INVALID_ARCHIVE))?;
        Ok(Self(match state {
            OpenState::Passthrough => CursorState::Passthrough,
            OpenState::Rar5(offset) => CursorState::Rar5 {
                file,
                file_len,
                offset,
                ended: false,
            },
            OpenState::Rar4(offset) => CursorState::Rar4 {
                file,
                file_len,
                offset,
                saw_member: false,
                ended: false,
            },
        }))
    }

    /// Advances over any non-file headers up to the next member or archive
    /// terminator before `RARReadHeaderEx`, rejecting truncated or corrupt
    /// headers before a damaged member can be emitted.
    pub(super) fn advance_before_header(&mut self) -> Result<(), Failure> {
        let result = match &mut self.0 {
            CursorState::Passthrough => Ok(()),
            CursorState::Rar5 {
                file,
                file_len,
                offset,
                ended,
            } => advance_rar5(file, *file_len, offset, ended),
            CursorState::Rar4 {
                file,
                file_len,
                offset,
                saw_member,
                ended,
            } => advance_rar4(file, *file_len, offset, saw_member, ended),
        };
        result.map_err(|()| Failure::from(INVALID_ARCHIVE))
    }

    /// Confirms the framing cursor reached a clean archive terminator before
    /// `ERAR_END_ARCHIVE` is translated into `Record::End`.
    pub(super) fn finish(&self) -> Result<(), Failure> {
        let ended = match &self.0 {
            CursorState::Passthrough => true,
            CursorState::Rar5 { ended, .. } | CursorState::Rar4 { ended, .. } => *ended,
        };
        if ended {
            Ok(())
        } else {
            Err(Failure::from(INVALID_ARCHIVE))
        }
    }
}

enum OpenState {
    Passthrough,
    Rar5(u64),
    Rar4(u64),
}

fn open_cursor(file: &mut File, file_len: u64) -> Result<OpenState, ()> {
    let sig = locate_signature(file, file_len)?;
    match sig.format {
        RarFormat::Rar14 => Ok(OpenState::Passthrough),
        RarFormat::Rar5 => open_rar5(file, file_len, sig.data_offset),
        RarFormat::Rar4 => open_rar4(file, file_len, sig.data_offset),
    }
}

fn open_rar5(file: &mut File, file_len: u64, mut offset: u64) -> Result<OpenState, ()> {
    while offset < file_len {
        let block = read_rar5_block(file, file_len, offset)?;
        match block.head_type {
            RAR5_HEAD_MAIN => return Ok(OpenState::Rar5(block.next_offset)),
            RAR5_HEAD_CRYPT => {
                return if file_len.saturating_sub(block.next_offset)
                    >= RAR5_MIN_ENCRYPTED_ARCHIVE_TAIL
                {
                    Ok(OpenState::Passthrough)
                } else {
                    Err(())
                };
            }
            RAR5_HEAD_ENDARC => return Err(()),
            _ => offset = block.next_offset,
        }
    }
    Err(())
}

fn open_rar4(file: &mut File, file_len: u64, offset: u64) -> Result<OpenState, ()> {
    let main = read_rar4_block(file, file_len, offset)?;
    if main.head_type != RAR4_HEAD_MAIN {
        return Err(());
    }
    if main.flags & RAR4_MHD_PASSWORD != 0 {
        return if file_len.saturating_sub(main.next_offset) >= RAR4_MIN_ENCRYPTED_BLOCK {
            Ok(OpenState::Passthrough)
        } else {
            Err(())
        };
    }
    Ok(OpenState::Rar4(main.next_offset))
}

fn advance_rar5(
    file: &mut File,
    file_len: u64,
    offset: &mut u64,
    ended: &mut bool,
) -> Result<(), ()> {
    if *ended {
        return Ok(());
    }
    while *offset < file_len {
        let block = read_rar5_block(file, file_len, *offset)?;
        *offset = block.next_offset;
        match block.head_type {
            RAR5_HEAD_FILE => return Ok(()),
            RAR5_HEAD_ENDARC => {
                *ended = true;
                return Ok(());
            }
            _ => {}
        }
    }
    Err(())
}

fn advance_rar4(
    file: &mut File,
    file_len: u64,
    offset: &mut u64,
    saw_member: &mut bool,
    ended: &mut bool,
) -> Result<(), ()> {
    if *ended {
        return Ok(());
    }
    while *offset < file_len {
        let block = read_rar4_block(file, file_len, *offset)?;
        *offset = block.next_offset;
        match block.head_type {
            RAR4_HEAD_FILE => {
                *saw_member = true;
                return Ok(());
            }
            RAR4_HEAD_ENDARC => {
                *ended = true;
                return Ok(());
            }
            _ => {}
        }
    }
    // RAR 1.5–2.x archives may omit HEAD3_ENDARC after members, but a 0-member
    // RAR4 archive without HEAD3_ENDARC is truncated after HEAD3_MAIN.
    if *saw_member {
        *ended = true;
        Ok(())
    } else {
        Err(())
    }
}

fn locate_signature(file: &mut File, file_len: u64) -> Result<Signature, ()> {
    let mut head = [0u8; 8];
    let head_len = usize::try_from(file_len.min(8)).unwrap_or(8);
    file.seek(SeekFrom::Start(0)).map_err(|_| ())?;
    file.read_exact(&mut head[..head_len]).map_err(|_| ())?;
    if let Some(sig) = match_signature(&head[..head_len], 0, false)? {
        return Ok(sig);
    }
    scan_sfx_signature(file, file_len)
}

fn scan_sfx_signature(file: &mut File, file_len: u64) -> Result<Signature, ()> {
    let limit = file_len.min(MAX_SFX_SIZE);
    let mut offset = 7u64;
    let mut buf = vec![0u8; SFX_SCAN_CHUNK];
    while offset < limit {
        let remaining = usize::try_from(limit - offset).unwrap_or(SFX_SCAN_CHUNK);
        let to_read = remaining.min(SFX_SCAN_CHUNK);
        let at_end = offset + to_read as u64 == limit;
        let scan_end = if at_end {
            to_read
        } else {
            to_read.saturating_sub(RAR5_SIGNATURE.len() - 1)
        };
        file.seek(SeekFrom::Start(offset)).map_err(|_| ())?;
        file.read_exact(&mut buf[..to_read]).map_err(|_| ())?;
        for i in 0..scan_end {
            if buf[i] != b'R' {
                continue;
            }
            if let Some(sig) = match_signature(&buf[i..to_read], offset + i as u64, true)? {
                return Ok(sig);
            }
        }
        if at_end {
            break;
        }
        offset += scan_end as u64;
    }
    Err(())
}

fn match_signature(bytes: &[u8], offset: u64, in_sfx: bool) -> Result<Option<Signature>, ()> {
    if bytes.starts_with(RAR5_SIGNATURE) {
        return Ok(Some(Signature {
            format: RarFormat::Rar5,
            data_offset: offset + RAR5_SIGNATURE.len() as u64,
        }));
    }
    if bytes.starts_with(RAR4_SIGNATURE) {
        return Ok(Some(Signature {
            format: RarFormat::Rar4,
            data_offset: offset + RAR4_SIGNATURE.len() as u64,
        }));
    }
    if bytes.starts_with(RAR_PREFIX) {
        // Matches UnRAR's RARFMT_FUTURE / malformed RAR5 8th-byte rejection.
        if bytes.get(6).is_some_and(|&ver| (1..5).contains(&ver)) {
            return Err(());
        }
        return Ok(None);
    }
    if bytes.starts_with(RAR14_SIGNATURE) && (!in_sfx || offset >= 28) {
        return Ok(Some(Signature {
            format: RarFormat::Rar14,
            data_offset: offset + RAR14_SIGNATURE.len() as u64,
        }));
    }
    Ok(None)
}

fn read_rar5_block(file: &mut File, file_len: u64, offset: u64) -> Result<Rar5Block, ()> {
    if offset
        .checked_add(RAR5_MIN_HEADER_SIZE as u64)
        .is_none_or(|end| end > file_len)
    {
        return Err(());
    }
    let mut head = [0u8; RAR5_MIN_HEADER_SIZE];
    file.seek(SeekFrom::Start(offset)).map_err(|_| ())?;
    file.read_exact(&mut head).map_err(|_| ())?;

    let head_crc = u32::from_le_bytes([head[0], head[1], head[2], head[3]]);
    let mut size_pos = 0usize;
    let block_size = read_vint(&head[4..], &mut size_pos).ok_or(())?;
    if block_size == 0 {
        return Err(());
    }
    let header_size = 4usize
        .checked_add(size_pos)
        .and_then(|base| base.checked_add(usize::try_from(block_size).ok()?))
        .ok_or(())?;
    if !(RAR5_MIN_HEADER_SIZE..=MAX_RAR5_HEADER_SIZE).contains(&header_size) {
        return Err(());
    }
    let header_end = offset.checked_add(header_size as u64).ok_or(())?;
    if header_end > file_len {
        return Err(());
    }

    let mut buf = vec![0u8; header_size];
    buf[..RAR5_MIN_HEADER_SIZE].copy_from_slice(&head);
    file.read_exact(&mut buf[RAR5_MIN_HEADER_SIZE..])
        .map_err(|_| ())?;
    if crc32(&buf[4..]) != head_crc {
        return Err(());
    }

    let mut pos = 4 + size_pos;
    let head_type = read_vint(&buf, &mut pos).ok_or(())?;
    let head_flags = read_vint(&buf, &mut pos).ok_or(())?;
    if head_flags & RAR5_HFL_EXTRA != 0 {
        let extra_size = read_vint(&buf, &mut pos).ok_or(())?;
        if extra_size >= header_size as u64 {
            return Err(());
        }
    }
    let data_size = if head_flags & RAR5_HFL_DATA != 0 {
        read_vint(&buf, &mut pos).ok_or(())?
    } else {
        0
    };
    let next_offset = header_end.checked_add(data_size).ok_or(())?;
    if next_offset > file_len {
        return Err(());
    }
    Ok(Rar5Block {
        head_type,
        next_offset,
    })
}

fn read_rar4_block(file: &mut File, file_len: u64, offset: u64) -> Result<Rar4Block, ()> {
    if offset
        .checked_add(RAR4_MIN_HEADER_SIZE as u64)
        .is_none_or(|end| end > file_len)
    {
        return Err(());
    }
    let mut head = [0u8; RAR4_MIN_HEADER_SIZE];
    file.seek(SeekFrom::Start(offset)).map_err(|_| ())?;
    file.read_exact(&mut head).map_err(|_| ())?;

    let head_crc = u16::from_le_bytes([head[0], head[1]]);
    let head_type = head[2];
    let flags = u16::from_le_bytes([head[3], head[4]]);
    let head_size = usize::from(u16::from_le_bytes([head[5], head[6]]));
    if head_size < RAR4_MIN_HEADER_SIZE {
        return Err(());
    }
    let header_end = offset.checked_add(head_size as u64).ok_or(())?;
    if header_end > file_len {
        return Err(());
    }

    let mut buf = vec![0u8; head_size];
    buf[..RAR4_MIN_HEADER_SIZE].copy_from_slice(&head);
    file.read_exact(&mut buf[RAR4_MIN_HEADER_SIZE..])
        .map_err(|_| ())?;

    let data_size = rar4_data_size(head_type, flags, &buf)?;
    verify_rar4_crc(head_type, flags, head_crc, &buf)?;
    let next_offset = header_end.checked_add(data_size).ok_or(())?;
    if next_offset > file_len {
        return Err(());
    }
    Ok(Rar4Block {
        head_type,
        flags,
        next_offset,
    })
}

fn rar4_data_size(head_type: u8, flags: u16, buf: &[u8]) -> Result<u64, ()> {
    match head_type {
        RAR4_HEAD_MAIN => {
            if buf.len() < RAR4_MAIN_HEADER_SIZE {
                return Err(());
            }
            Ok(0)
        }
        RAR4_HEAD_FILE | RAR4_HEAD_SERVICE => {
            if buf.len() < RAR4_FILE_HEADER_SIZE {
                return Err(());
            }
            let low = read_u32_le(buf, 7)?;
            if flags & RAR4_LHD_LARGE != 0 {
                if buf.len() < 40 {
                    return Err(());
                }
                let high = read_u32_le(buf, 32)?;
                Ok((u64::from(high) << 32) | u64::from(low))
            } else {
                Ok(u64::from(low))
            }
        }
        RAR4_HEAD_PROTECT | RAR4_HEAD_OLDSERVICE => Ok(u64::from(read_u32_le(buf, 7)?)),
        RAR4_HEAD_CMT | RAR4_HEAD_ENDARC => Ok(0),
        _ if flags & RAR4_LONG_BLOCK != 0 => Ok(u64::from(read_u32_le(buf, 7)?)),
        _ => Ok(0),
    }
}

fn verify_rar4_crc(head_type: u8, flags: u16, expected: u16, buf: &[u8]) -> Result<(), ()> {
    if is_rar4_crc_exempt(head_type, flags, buf) {
        return Ok(());
    }
    let slice = match head_type {
        RAR4_HEAD_MAIN if flags & RAR4_MHD_COMMENT != 0 => &buf[2..RAR4_MAIN_HEADER_SIZE],
        RAR4_HEAD_CMT => &buf[2..buf.len().min(RAR4_MAIN_HEADER_SIZE)],
        _ => &buf[2..],
    };
    if (crc32(slice) & 0xffff) as u16 == expected {
        Ok(())
    } else {
        Err(())
    }
}

fn is_rar4_crc_exempt(head_type: u8, flags: u16, buf: &[u8]) -> bool {
    match head_type {
        RAR4_HEAD_SIGN | RAR4_HEAD_AV => true,
        RAR4_HEAD_OLDSERVICE => {
            buf.len() >= 13 && u16::from_le_bytes([buf[11], buf[12]]) == RAR4_UO_SUBTYPE
        }
        RAR4_HEAD_FILE | RAR4_HEAD_SERVICE => flags & RAR4_LHD_COMMENT != 0,
        RAR4_HEAD_ENDARC => {
            flags & RAR4_EARC_REVSPACE != 0
                && buf.len() >= 7
                && buf[buf.len() - 7..].iter().all(|&b| b == 0)
        }
        _ => false,
    }
}

fn read_u32_le(buf: &[u8], offset: usize) -> Result<u32, ()> {
    let bytes: [u8; 4] = buf
        .get(offset..offset + 4)
        .ok_or(())?
        .try_into()
        .map_err(|_| ())?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_vint(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *pos < bytes.len() && shift < 64 {
        let byte = bytes[*pos];
        *pos += 1;
        let part = u64::from(byte & 0x7f);
        if shift == 63 && part > 1 {
            return None;
        }
        result |= part << shift;
        if byte & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0u32; 256];
        let mut i = 0;
        while i < 256 {
            let mut crc = i as u32;
            let mut bit = 0;
            while bit < 8 {
                crc = if crc & 1 != 0 {
                    (crc >> 1) ^ 0xedb8_8320
                } else {
                    crc >> 1
                };
                bit += 1;
            }
            table[i] = crc;
            i += 1;
        }
        table
    };
    let mut crc = 0xffff_ffffu32;
    for &byte in bytes {
        crc = TABLE[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    !crc
}

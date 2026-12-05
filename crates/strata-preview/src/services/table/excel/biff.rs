// SPDX-License-Identifier: MIT
//! Calamine supplies XLS cell values and the epoch, but not their number-format
//! codes. Read just the BIFF format references of the first sheet (MS-XLS).

use std::{collections::HashMap, io::Read, path::Path};

use super::Position;
use crate::services::table::WORKBOOK_BYTE_LIMIT;

#[derive(Default)]
pub(super) struct Styles {
    custom: HashMap<u16, String>,
    xfs: Vec<u16>,
    cells: HashMap<Position, u16>,
}

impl Styles {
    pub(super) fn read(path: &Path) -> Option<Self> {
        let mut file = cfb::open(path).ok()?;
        let stream = if file.is_stream("Workbook") {
            "Workbook"
        } else {
            "Book"
        };
        let mut stream = file.open_stream(stream).ok()?;
        if stream.len() > WORKBOOK_BYTE_LIMIT {
            return None;
        }
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).ok()?;
        Self::from_stream(&bytes)
    }

    fn from_stream(bytes: &[u8]) -> Option<Self> {
        let mut styles = Self::default();
        let mut sheet = None;
        let mut unicode = true;
        let mut codepage = 1252;
        for (kind, data) in records(bytes) {
            match kind {
                0x0809 => unicode = word(data)? == 0x0600, // BOF
                0x0042 => codepage = word(data)?,
                0x0085 if sheet.is_none() => {
                    // BoundSheet: stream offset in tab order
                    sheet = Some(u32::from_le_bytes(*data.first_chunk()?) as usize);
                }
                0x00e0 => styles.xfs.push(word(data.get(2..)?)?),
                0x041e => {
                    let id = word(data)?;
                    if let Some(code) = format_string(data.get(2..)?, unicode, codepage) {
                        styles.custom.insert(id, code);
                    }
                }
                _ => (),
            }
        }
        for (kind, data) in records(bytes.get(sheet?..)?) {
            styles.record_cells(kind, data);
        }
        Some(styles)
    }

    fn record_cells(&mut self, kind: u16, data: &[u8]) {
        let Some(([r0, r1, c0, c1], body)) = data.split_first_chunk() else {
            return;
        };
        let row = u32::from(u16::from_le_bytes([*r0, *r1]));
        let col = u32::from(u16::from_le_bytes([*c0, *c1]));
        match kind {
            0x0203 | 0x027e | 0x0006 => {
                // Number, RK, or a cached Formula result
                if let Some(xf) = word(body) {
                    self.cells.insert((row, col), xf);
                }
            }
            0x00bd => {
                // MulRK: one (XF, RK) pair per column, then a final column index
                let (pairs, _) = body.as_chunks::<6>();
                for (col, rk) in (col..).zip(pairs) {
                    self.cells
                        .insert((row, col), u16::from_le_bytes([rk[0], rk[1]]));
                }
            }
            _ => (),
        }
    }

    pub(super) fn number_format(&self, pos: Position) -> Option<(u16, Option<&str>)> {
        let id = *self.xfs.get(usize::from(*self.cells.get(&pos)?))?;
        Some((id, self.custom.get(&id).map(String::as_str)))
    }
}

fn records(mut bytes: &[u8]) -> impl Iterator<Item = (u16, &[u8])> {
    std::iter::from_fn(move || {
        let ([k0, k1, n0, n1], rest) = bytes.split_first_chunk()?;
        let (body, next) = rest.split_at_checked(usize::from(u16::from_le_bytes([*n0, *n1])))?;
        bytes = next;
        Some((u16::from_le_bytes([*k0, *k1]), body))
    })
    .take_while(|(kind, _)| *kind != 0x000a) // EOF of this substream
}

fn word(bytes: &[u8]) -> Option<u16> {
    bytes.first_chunk().copied().map(u16::from_le_bytes)
}

fn format_string(data: &[u8], unicode: bool, codepage: u16) -> Option<String> {
    if !unicode {
        let (&length, text) = data.split_first()?;
        return Some(
            codepage::to_encoding(codepage)?
                .decode(text.get(..usize::from(length))?)
                .0
                .into_owned(),
        );
    }
    let length = usize::from(word(data)?);
    let (&flags, text) = data.get(2..)?.split_first()?;
    if flags & 1 == 0 {
        return Some(
            text.get(..length)?
                .iter()
                .copied()
                .map(char::from)
                .collect(),
        );
    }
    let (pairs, _) = text.get(..length * 2)?.as_chunks::<2>();
    let units = pairs.iter().copied().map(u16::from_le_bytes);
    char::decode_utf16(units).collect::<Result<_, _>>().ok()
}

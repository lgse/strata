// SPDX-License-Identifier: MIT
//! The `VS_VERSIONINFO` resource: nested, length-prefixed blocks with UTF-16 keys.

use super::pe::{u16_at, u32_at};

const FIXED_INFO_SIGNATURE: u32 = 0xfeef_04bd;

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct VersionInfo {
    pub(super) product_name: Option<String>,
    pub(super) file_description: Option<String>,
    pub(super) file_version: Option<String>,
    pub(super) company_name: Option<String>,
}

struct Block<'a> {
    key: String,
    /// Everything after the key: the value, then any nested blocks.
    body: &'a [u8],
    value_bytes: usize,
}

impl<'a> Block<'a> {
    fn children(&self) -> Blocks<'a> {
        let start = align(self.value_bytes);
        Blocks(self.body.get(start..).unwrap_or_default())
    }
}

/// Sibling blocks, up to the first malformed one.
struct Blocks<'a>(&'a [u8]);

impl<'a> Iterator for Blocks<'a> {
    type Item = Block<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let length = usize::from(u16_at(self.0, 0)?);
        let value_length = usize::from(u16_at(self.0, 2)?);
        let is_text = u16_at(self.0, 4)? == 1;
        let bytes = self.0.get(..length)?;
        let key = text(bytes.get(6..)?);
        let body = align(6 + (key.encode_utf16().count() + 1) * 2);
        self.0 = self.0.get(align(length)..).unwrap_or_default();
        Some(Block {
            key,
            body: bytes.get(body..).unwrap_or_default(),
            value_bytes: if is_text {
                value_length * 2
            } else {
                value_length
            },
        })
    }
}

fn align(offset: usize) -> usize {
    offset.next_multiple_of(4)
}

fn text(bytes: &[u8]) -> String {
    let units = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .take_while(|unit| *unit != 0);
    char::decode_utf16(units)
        .map(|character| character.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

fn fixed_file_version(value: &[u8]) -> Option<String> {
    if u32_at(value, 0)? != FIXED_INFO_SIGNATURE {
        return None;
    }
    let (high, low) = (u32_at(value, 8)?, u32_at(value, 12)?);
    (high != 0 || low != 0).then(|| {
        format!(
            "{}.{}.{}.{}",
            high >> 16,
            high & 0xffff,
            low >> 16,
            low & 0xffff
        )
    })
}

pub(super) fn parse(bytes: &[u8]) -> VersionInfo {
    let mut info = VersionInfo::default();
    let Some(root) = Blocks(bytes).next() else {
        return info;
    };
    let strings = root
        .children()
        .filter(|block| block.key == "StringFileInfo")
        .flat_map(|strings| strings.children())
        .flat_map(|table| table.children());
    for string in strings {
        let field = match string.key.as_str() {
            "ProductName" => &mut info.product_name,
            "FileDescription" => &mut info.file_description,
            "FileVersion" => &mut info.file_version,
            "CompanyName" => &mut info.company_name,
            _ => continue,
        };
        // Compilers disagree on the unit of a string's length, so it ends at its NUL.
        let value = text(string.body);
        if field.is_none() && !value.trim().is_empty() {
            *field = Some(value);
        }
    }
    info.file_version = info.file_version.or_else(|| fixed_file_version(root.body));
    info
}

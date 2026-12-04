// SPDX-License-Identifier: MIT

use super::FileEntry;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    TarGz,
    Tar,
    Rar,
}

impl ArchiveFormat {
    /// Recognized archive filename suffixes, compound suffixes before single ones.
    pub(super) const SUFFIXES: &[(&str, Self)] = &[
        (".tar.gz", Self::TarGz),
        (".tgz", Self::TarGz),
        (".tar", Self::Tar),
        (".zip", Self::Zip),
        (".skill", Self::Zip),
        (".7z", Self::SevenZ),
        (".rar", Self::Rar),
    ];

    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::TarGz => "tar.gz",
            Self::Tar => "tar",
            Self::Rar => "rar",
        }
    }

    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZ | Self::Rar)
    }

    pub fn from_extension(name: &str) -> Option<Self> {
        Self::SUFFIXES.iter().find_map(|&(suffix, format)| {
            let enabled = cfg!(feature = "rar") || format != Self::Rar;
            (enabled && strip_ascii_suffix(name, suffix).is_some()).then_some(format)
        })
    }

    /// Removes a recognized archive suffix when a non-dot stem remains.
    pub fn stem(name: &str) -> &str {
        let stem = Self::SUFFIXES
            .iter()
            .find_map(|&(suffix, _)| strip_ascii_suffix(name, suffix))
            .unwrap_or(name);
        if stem.trim_matches('.').is_empty() {
            name
        } else {
            stem
        }
    }

    pub fn for_entry(entry: &FileEntry) -> Option<Self> {
        if !entry.is_file() || entry.location.native_path().is_none() {
            return None;
        }
        Self::from_extension(&entry.display_name)
    }
}

fn strip_ascii_suffix<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    let prefix_len = name.len().checked_sub(suffix.len())?;
    (name.is_char_boundary(prefix_len) && name[prefix_len..].eq_ignore_ascii_case(suffix))
        .then(|| &name[..prefix_len])
}

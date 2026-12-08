// SPDX-License-Identifier: MIT

use super::FileEntry;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveCompression {
    None,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
}

/// Which decoder an [`ArchiveFormat`] needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveLayout {
    Zip,
    SevenZ,
    Rar,
    /// A tarball, compressed as a whole or not at all.
    Tar(ArchiveCompression),
    /// One compressed file that is not a tarball.
    Single(ArchiveCompression),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveFormat {
    Zip,
    SevenZ,
    TarGz,
    TarXz,
    TarZst,
    TarBz2,
    Tar,
    Gz,
    Xz,
    Zst,
    Bz2,
    Rar,
}

impl ArchiveFormat {
    /// Recognized archive filename suffixes, compound suffixes before single ones.
    pub(super) const SUFFIXES: &[(&str, Self)] = &[
        (".tar.gz", Self::TarGz),
        (".tgz", Self::TarGz),
        (".tar.xz", Self::TarXz),
        (".txz", Self::TarXz),
        (".tar.zst", Self::TarZst),
        (".tzst", Self::TarZst),
        (".tar.bz2", Self::TarBz2),
        (".tbz", Self::TarBz2),
        (".tbz2", Self::TarBz2),
        (".tar", Self::Tar),
        (".gz", Self::Gz),
        (".xz", Self::Xz),
        (".zst", Self::Zst),
        (".bz2", Self::Bz2),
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
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::TarBz2 => "tar.bz2",
            Self::Tar => "tar",
            Self::Gz => "gz",
            Self::Xz => "xz",
            Self::Zst => "zst",
            Self::Bz2 => "bz2",
            Self::Rar => "rar",
        }
    }

    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZ | Self::Rar)
    }

    pub fn layout(self) -> ArchiveLayout {
        match self {
            Self::Zip => ArchiveLayout::Zip,
            Self::SevenZ => ArchiveLayout::SevenZ,
            Self::Rar => ArchiveLayout::Rar,
            Self::Tar => ArchiveLayout::Tar(ArchiveCompression::None),
            Self::TarGz => ArchiveLayout::Tar(ArchiveCompression::Gzip),
            Self::TarXz => ArchiveLayout::Tar(ArchiveCompression::Xz),
            Self::TarZst => ArchiveLayout::Tar(ArchiveCompression::Zstd),
            Self::TarBz2 => ArchiveLayout::Tar(ArchiveCompression::Bzip2),
            Self::Gz => ArchiveLayout::Single(ArchiveCompression::Gzip),
            Self::Xz => ArchiveLayout::Single(ArchiveCompression::Xz),
            Self::Zst => ArchiveLayout::Single(ArchiveCompression::Zstd),
            Self::Bz2 => ArchiveLayout::Single(ArchiveCompression::Bzip2),
        }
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

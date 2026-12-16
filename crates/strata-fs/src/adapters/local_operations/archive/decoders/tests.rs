// SPDX-License-Identifier: MIT

mod cancellation_and_damage;
mod layout_and_metadata;
mod passwords;

use std::{
    error::Error,
    ffi::OsStr,
    fs,
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use super::{
    super::fixtures::{
        FixtureMember, always_cancelled, completed_extract, corrupt_gzip_trailer, expected_mode,
        extract_zip, never_cancelled, patch_zip_external_attributes, patch_zip_uncompressed_size,
        split_into_gzip_members, write_7z_entries, write_7z_stored, write_compression_fixture,
        write_members, write_tar_entries, write_zip, write_zip_stored, zip_extended_timestamp,
    },
    ArchiveError, ArchiveOutcome, INVALID_ARCHIVE, extract_7z_from_reader, extract_tar,
    extract_zip_from_archive,
};
use crate::{
    model::{ArchiveLayout, Location},
    services::{ArchiveFormat, TransferReport},
};

const STORED_TIME: u64 = 1_000_000_000;

struct Decoder<'a> {
    format: ArchiveFormat,
    name: Option<&'a str>,
    password: Option<&'a str>,
    progress: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
}

impl<'a> Decoder<'a> {
    fn new(format: ArchiveFormat) -> Self {
        Self {
            format,
            name: None,
            password: None,
            progress: Arc::new(AtomicUsize::new(0)),
            cancelled: never_cancelled(),
        }
    }
    fn with_password(format: ArchiveFormat, password: Option<&'a str>) -> Self {
        Self {
            password,
            ..Self::new(format)
        }
    }
    fn named(self, name: &'a str) -> Self {
        Self {
            name: Some(name),
            ..self
        }
    }
    fn cancelled(self) -> Self {
        Self {
            cancelled: always_cancelled(),
            ..self
        }
    }
    fn progress(&self) -> usize {
        self.progress.load(Ordering::Relaxed)
    }

    fn run(
        &self,
        archive: &Path,
        destination: &Path,
    ) -> Result<ArchiveOutcome<Option<String>>, ArchiveError> {
        let name = self
            .name
            .or_else(|| archive.file_name().and_then(OsStr::to_str))
            .unwrap_or("archive");
        let mut report = TransferReport::default();
        match self.format.layout() {
            ArchiveLayout::Zip => {
                let mut z =
                    zip::ZipArchive::new(fs::File::open(archive).map_err(super::archive_failed)?)
                        .map_err(super::zip_error)?;
                extract_zip_from_archive(
                    &mut z,
                    destination,
                    name,
                    self.password,
                    &self.progress,
                    &self.cancelled,
                    &mut report,
                )
            }
            ArchiveLayout::SevenZ => extract_7z_from_reader(
                fs::File::open(archive).map_err(super::archive_failed)?,
                destination,
                name,
                self.password
                    .map(sevenz_rust2::Password::from)
                    .unwrap_or_default(),
                &self.progress,
                &self.cancelled,
                &mut report,
            ),
            ArchiveLayout::Tar(compression) => extract_tar(
                archive,
                destination,
                name,
                compression,
                &self.progress,
                &self.cancelled,
                &mut report,
            ),
            ArchiveLayout::Rar | ArchiveLayout::Single(_) => unreachable!(),
        }
    }

    fn extract(
        &self,
        archive: &Path,
        destination: &Path,
    ) -> Result<Option<String>, Box<dyn Error>> {
        Ok(completed_extract(self.run(archive, destination)?)?)
    }
}

fn write_files(
    archive: &Path,
    format: ArchiveFormat,
    entries: &[(&str, &[u8])],
) -> Result<(), Box<dyn Error>> {
    match format.layout() {
        ArchiveLayout::Zip => write_zip(archive, entries),
        ArchiveLayout::SevenZ => write_7z_entries(archive, entries),
        ArchiveLayout::Tar(compression) => {
            let entries: Vec<_> = entries
                .iter()
                .map(|(n, c)| (tar::EntryType::Regular, *n, *c))
                .collect();
            write_tar_entries(archive, &entries, compression)
        }
        ArchiveLayout::Rar | ArchiveLayout::Single(_) => unreachable!(),
    }
}

fn push_7z_files(
    writer: &mut sevenz_rust2::ArchiveWriter<fs::File>,
    entries: &[(&str, &[u8])],
    solid: bool,
) -> Result<(), Box<dyn Error>> {
    if solid {
        writer.push_archive_entries(
            entries
                .iter()
                .map(|(n, _)| sevenz_rust2::ArchiveEntry::new_file(n))
                .collect(),
            entries
                .iter()
                .map(|(_, c)| Cursor::new(*c).into())
                .collect(),
        )?;
    } else {
        for (n, c) in entries {
            writer.push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file(n),
                Some(Cursor::new(*c)),
            )?;
        }
    }
    Ok(())
}

fn corrupt_stored_payload(
    archive: &Path,
    payload: &[u8],
    flip: u8,
) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = fs::read(archive)?;
    let off = bytes
        .windows(payload.len())
        .position(|w| w == payload)
        .ok_or("payload not found")?;
    bytes[off] ^= flip;
    fs::write(archive, &bytes)?;
    Ok(bytes)
}

fn locations(dir: &Path, names: &[&str]) -> Vec<Location> {
    names.iter().map(|n| Location::local(dir.join(n))).collect()
}

fn not_attempted_of(outcome: ArchiveOutcome<Option<String>>, ctx: &str) -> Vec<Location> {
    match outcome {
        ArchiveOutcome::Cancelled {
            completed,
            failed,
            not_attempted,
        } => {
            assert!(completed.is_empty() && failed.is_empty(), "{ctx}");
            not_attempted
        }
        ArchiveOutcome::Completed(n) => panic!("{ctx}: continued after cancel: {n:?}"),
    }
}

fn assert_failed_keeping(
    result: &Result<ArchiveOutcome<Option<String>>, ArchiveError>,
    name: &str,
    ctx: &str,
) {
    let kept = format!("{INVALID_ARCHIVE} Extracted entries remain in “{name}”.");
    assert!(
        matches!(result, Err(ArchiveError::Failed(m)) if *m == kept),
        "{ctx}: {result:?}"
    );
}

fn assert_empty(dir: &Path) -> Result<(), Box<dyn Error>> {
    assert!(
        fs::read_dir(dir)?.next().is_none(),
        "`{}` not empty",
        dir.display()
    );
    Ok(())
}

fn assert_contents(dir: &Path, files: &[(&str, &[u8])]) -> Result<(), Box<dyn Error>> {
    for (n, c) in files {
        assert_eq!(fs::read(dir.join(n))?, *c, "`{n}`");
    }
    Ok(())
}

fn assert_symlink(path: &Path, target: impl AsRef<Path>) -> Result<(), Box<dyn Error>> {
    assert!(
        fs::symlink_metadata(path)?.file_type().is_symlink()
            && fs::read_link(path)? == target.as_ref()
    );
    Ok(())
}

fn assert_hard_link(link: &Path, original: &Path) -> Result<(), Box<dyn Error>> {
    assert_eq!(fs::metadata(link)?.ino(), fs::metadata(original)?.ino());
    Ok(())
}

fn assert_mode_and_time(
    path: &Path,
    stored_mode: u32,
    modified: i64,
) -> Result<(), Box<dyn Error>> {
    let meta = fs::metadata(path)?;
    assert_eq!(
        meta.permissions().mode() & 0o7777,
        expected_mode(stored_mode)
    );
    assert_eq!(meta.mtime(), modified);
    Ok(())
}

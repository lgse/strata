// SPDX-License-Identifier: MIT

use super::{
    super::{ArchiveError, COPY_BUF, archive_failed, check_archive_cancelled, copy_with_big_buf},
    ArchiveSource, CompressionIo, compression_result, encoder_failure, io_text, is_incompressible,
    pipeline::{self, Limits, Pipeline, Stop, encode_in_order},
    source::{MemberReader, SourceDisk},
    source_metadata, unix_seconds, visit_archive_entries,
};
use ::zip::{
    AesMode, CompressionMethod, DateTime, PreparedZipFile, ZipArchive, ZipWriter,
    result::{ZipError, ZipResult},
    write::{FileOptions, FullFileOptions, SimpleFileOptions, ZipFileBuilder},
};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Cursor, Seek, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::SystemTime,
};

/// Deflate needs little memory itself, so this is mostly finished members.
const MOST_MEMORY: usize = 256 << 20;

enum ZipMember<'env> {
    Folder(String, FullFileOptions<'env, 'static>),
    Link {
        name: String,
        target: String,
        options: FullFileOptions<'env, 'static>,
    },
    Compressed(PreparedZipFile),
    /// An archive of just this member, as the crate cannot prepare encrypted ones.
    Encrypted {
        archive: ZipArchive<Cursor<Vec<u8>>>,
        size: usize,
    },
    /// Encoded straight into the archive: too large to hold in memory, or not worth it.
    Streamed(ZipSource<'env>),
}

struct ZipSource<'env> {
    name: String,
    options: FullFileOptions<'env, 'static>,
    encrypted: bool,
    file: File,
    size: u64,
}

impl pipeline::Member for ZipMember<'_> {
    fn held_bytes(&self) -> usize {
        match self {
            Self::Folder(..) | Self::Link { .. } => pipeline::ENTRY_BYTES,
            Self::Compressed(file) => {
                pipeline::ENTRY_BYTES + usize::try_from(file.compressed_size()).unwrap_or(0)
            }
            Self::Encrypted { size, .. } => pipeline::ENTRY_BYTES + size,
            Self::Streamed(_) => pipeline::OPEN_FILE_BYTES,
        }
    }
}

impl<'env> ZipSource<'env> {
    fn charge(&self, disk: &SourceDisk) -> usize {
        usize::try_from(self.size)
            .unwrap_or(usize::MAX)
            .saturating_add(disk.chunk(self.size))
            .saturating_add(pipeline::ENCODER_BYTES)
    }

    fn encode(
        mut self,
        disk: &SourceDisk,
        stop: &Stop<'_>,
    ) -> Result<ZipMember<'env>, ArchiveError> {
        let mut reader = MemberReader::new(&self.file, self.size, disk, stop);
        let encoded = if self.encrypted {
            self.encrypt(&mut reader)
        } else {
            self.compress(&mut reader)
        };
        if reader.outgrown() {
            self.file.rewind().map_err(|error| io_text(&error))?;
            return Ok(ZipMember::Streamed(self));
        }
        encoded.map_err(|error| archive_failed(zip_text(error)))
    }

    fn compress(&self, reader: &mut MemberReader<'_>) -> ZipResult<ZipMember<'env>> {
        let mut builder = ZipFileBuilder::new(&self.name, self.options.clone())?;
        reader.copy_to(&mut builder)?;
        builder.finish().map(ZipMember::Compressed)
    }

    fn encrypt(&self, reader: &mut MemberReader<'_>) -> ZipResult<ZipMember<'env>> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file(&self.name, self.options.clone())?;
        reader.copy_to(&mut writer)?;
        let bytes = writer.finish()?;
        Ok(ZipMember::Encrypted {
            size: bytes.get_ref().len(),
            archive: ZipArchive::new(bytes)?,
        })
    }
}

fn zip_text(error: ZipError) -> String {
    match error {
        ZipError::Io(error) => io_text(&error),
        error => encoder_failure(&error),
    }
}

/// DOS timestamps use local time and can only represent 1980–2107.
fn zip_datetime(modified: Option<SystemTime>) -> DateTime {
    let Some(local) = modified
        .and_then(unix_seconds)
        .and_then(|seconds| i64::try_from(seconds).ok())
        .and_then(|seconds| glib::DateTime::from_unix_local(seconds).ok())
    else {
        return DateTime::DEFAULT;
    };
    let part = |value: i32| u8::try_from(value).unwrap_or_default();
    match u16::try_from(local.year()).unwrap_or_default() {
        ..1980 => DateTime::DEFAULT,
        2108.. => {
            DateTime::from_date_and_time(2107, 12, 31, 23, 59, 58).unwrap_or(DateTime::DEFAULT)
        }
        year => DateTime::from_date_and_time(
            year,
            part(local.month()),
            part(local.day_of_month()),
            part(local.hour()),
            part(local.minute()),
            part(local.second()),
        )
        .unwrap_or(DateTime::DEFAULT),
    }
}

fn zip_member_options<'k, 'n>(
    base: FileOptions<'k, 'n, ()>,
    modified: Option<SystemTime>,
    mode: Option<u32>,
) -> Result<FullFileOptions<'k, 'n>, String> {
    let mut options = base
        .last_modified_time(zip_datetime(modified))
        .into_full_options();
    if let Some(mode) = mode {
        options = options.unix_permissions(mode);
    }
    if let Some(seconds) = modified
        .and_then(unix_seconds)
        .and_then(|seconds| i32::try_from(seconds).ok())
    {
        // Flags byte 1: only the modification time follows.
        let mut field = vec![1];
        field.extend_from_slice(&seconds.to_le_bytes());
        options
            .add_extra_field(0x5455, field, false)
            .map_err(zip_text)?;
    }
    Ok(options)
}

fn stored(password: Option<&str>) -> FileOptions<'_, 'static, ()> {
    encrypted(
        SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        password,
    )
}

fn deflated(password: Option<&str>) -> FileOptions<'_, 'static, ()> {
    encrypted(
        SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(6)),
        password,
    )
}

fn encrypted<'env>(
    options: SimpleFileOptions,
    password: Option<&'env str>,
) -> FileOptions<'env, 'static, ()> {
    match password {
        Some(password) => options.with_aes_encryption(AesMode::Aes256, password),
        None => options,
    }
}

fn submit<'env>(
    pipeline: &mut Pipeline<'_, 'env, '_, ZipMember<'env>>,
    path: &Path,
    source: &ArchiveSource,
    password: Option<&'env str>,
    disk: &'env SourceDisk,
) -> Result<(), ArchiveError> {
    let name = path.to_str().map(str::to_owned).ok_or_else(|| {
        archive_failed(rust_i18n::t!(
            "ZIP cannot preserve the non-UTF-8 name of %{path}. Use TAR instead.",
            path = path.display()
        ))
    })?;
    let (modified, mode) = source_metadata(source)?;
    let file = match source {
        ArchiveSource::Directory(_) => {
            let options = zip_member_options(stored(password), modified, mode)?;
            return pipeline.pass(ZipMember::Folder(name, options));
        }
        ArchiveSource::Symlink { target, .. } => {
            let target = target.to_str().map(str::to_owned).ok_or_else(|| {
                archive_failed(rust_i18n::t!(
                    "ZIP cannot preserve the non-UTF-8 link target of %{path}. Use TAR instead.",
                    path = path.display()
                ))
            })?;
            return pipeline.pass(ZipMember::Link {
                name,
                target,
                options: zip_member_options(stored(password), modified, None)?,
            });
        }
        ArchiveSource::File(file) => file,
    };
    let is_stored = is_incompressible(path);
    let base = if is_stored {
        stored(password)
    } else {
        deflated(password)
    };
    let member = ZipSource {
        name,
        options: zip_member_options(base, modified, mode)?,
        encrypted: password.is_some(),
        file: file.try_clone().map_err(|error| io_text(&error))?,
        size: file.metadata().map_err(|error| io_text(&error))?.len(),
    };
    let charge = member.charge(disk);
    if pipeline.limits().allows(charge, member.size, is_stored) {
        pipeline.encode(charge, move |stop| member.encode(disk, stop))
    } else {
        pipeline.pass(ZipMember::Streamed(member))
    }
}

fn write_member<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    member: ZipMember<'_>,
    progress: &AtomicUsize,
    cancelled: &AtomicBool,
) -> Result<(), ArchiveError> {
    let written = match member {
        ZipMember::Folder(name, options) => {
            return writer
                .add_directory(name, options)
                .map_err(|error| archive_failed(zip_text(error)));
        }
        ZipMember::Link {
            name,
            target,
            options,
        } => writer.add_symlink(name, target, options),
        ZipMember::Compressed(file) => writer.add_prepared_file(file),
        ZipMember::Encrypted { archive, .. } => writer.merge_archive(archive),
        ZipMember::Streamed(member) => {
            writer
                .start_file(member.name, member.options)
                .map_err(zip_text)?;
            let file = BufReader::with_capacity(COPY_BUF, member.file);
            copy_with_big_buf(file, writer, cancelled)?;
            Ok(())
        }
    };
    written.map_err(zip_text)?;
    check_archive_cancelled(cancelled)?;
    progress.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

pub(in super::super) fn compress_zip(
    file: impl Write + Seek,
    entries: &[std::path::PathBuf],
    password: Option<&str>,
    progress: &Arc<AtomicUsize>,
    cancelled: &AtomicBool,
) -> Result<(), ArchiveError> {
    compression_result(cancelled, || {
        let output = BufWriter::with_capacity(COPY_BUF, CompressionIo::new(file, cancelled));
        let mut writer = ZipWriter::new(output);
        let disk = SourceDisk::of(entries);
        encode_in_order(
            Limits::for_system(MOST_MEMORY),
            cancelled,
            &mut |member| write_member(&mut writer, member, progress, cancelled),
            |pipeline| {
                visit_archive_entries(entries, cancelled, &mut |path, source| {
                    submit(pipeline, path, source, password, &disk)
                })
            },
        )?;
        check_archive_cancelled(cancelled)?;
        writer
            .finish()
            .map_err(zip_text)?
            .into_inner()
            .map_err(|error| io_text(error.error()))?;
        Ok(())
    })
}

// SPDX-License-Identifier: MIT

use super::{
    super::{
        ArchiveError, COPY_BUF, archive_failed, check_archive_cancelled,
        decoders::FILE_ATTRIBUTE_UNIX_EXTENSION,
    },
    ArchiveSource, CompressionIo, compression_result, encoder_failure, io_text, is_incompressible,
    pipeline::{self, Limits, Pipeline, Stop, encode_in_order},
    source::{MemberReader, SourceDisk},
    visit_archive_entries,
};
use sevenz_rust2::{
    ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod, NtTime, PreparedBlock,
    encoder_options::{AesEncoderOptions, EncoderOptions, Lzma2Options},
};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Seek, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::SystemTime,
};

const LEVEL: u32 = 6;
const LARGEST_DICTIONARY: u64 = 8 << 20;
/// Leaves room for eight encoders with the largest dictionary, about 96 MiB each.
const MOST_MEMORY: usize = 1 << 30;

enum SevenZMember {
    Folder(ArchiveEntry),
    Block(PreparedBlock),
    /// Encoded straight into the archive: too large to hold in memory, or not worth it.
    Streamed(SevenZFile),
}

struct SevenZFile {
    entry: ArchiveEntry,
    file: File,
    size: u64,
    stored: bool,
    methods: Arc<Vec<EncoderConfiguration>>,
}

impl pipeline::Member for SevenZMember {
    fn held_bytes(&self) -> usize {
        match self {
            Self::Folder(_) => pipeline::ENTRY_BYTES,
            Self::Block(block) => pipeline::ENTRY_BYTES + block.compressed_len(),
            Self::Streamed(_) => pipeline::OPEN_FILE_BYTES,
        }
    }
}

impl SevenZFile {
    /// What encoding this in memory takes: the output, the read buffer and the encoder, whose
    /// window, hash table and match tree come to less than 12 bytes per dictionary byte.
    fn charge(&self, disk: &SourceDisk) -> usize {
        let output = usize::try_from(self.size).unwrap_or(usize::MAX);
        let dictionary = if self.stored {
            0
        } else {
            dictionary_size(self.size) as usize
        };
        output
            .saturating_add(disk.chunk(self.size))
            .saturating_add(12 * dictionary)
            .saturating_add(pipeline::ENCODER_BYTES)
    }

    fn encode(mut self, disk: &SourceDisk, stop: &Stop<'_>) -> Result<SevenZMember, ArchiveError> {
        let mut reader = MemberReader::new(&self.file, self.size, disk, stop);
        let prepared = sevenz_rust2::prepare_block(
            self.methods.clone(),
            vec![self.entry.clone()],
            vec![(&mut reader).into()],
        );
        if reader.outgrown() {
            self.file.rewind().map_err(|error| io_text(&error))?;
            return Ok(SevenZMember::Streamed(self));
        }
        prepared
            .map(SevenZMember::Block)
            .map_err(|error| archive_failed(sevenz_text(error)))
    }
}

fn sevenz_text(error: sevenz_rust2::Error) -> String {
    match error {
        sevenz_rust2::Error::Io(error, _) | sevenz_rust2::Error::FileOpen(error, _) => {
            io_text(&error)
        }
        error => encoder_failure(&error),
    }
}

/// Members are encoded independently, so a dictionary larger than the member is wasted.
fn dictionary_size(member_size: u64) -> u32 {
    member_size.min(LARGEST_DICTIONARY) as u32
}

/// LZMA2 stays single-threaded for each member: the crate's own threads queue whole chunks and
/// do not notice a cancellation while the writer waits for them.
fn member_methods(path: &Path, size: u64, password: Option<&str>) -> Vec<EncoderConfiguration> {
    let codec = if is_incompressible(path) {
        EncoderConfiguration::new(EncoderMethod::COPY)
    } else {
        let mut options = Lzma2Options::from_level(LEVEL);
        options.set_dictionary_size(dictionary_size(size));
        EncoderConfiguration::new(EncoderMethod::LZMA2).with_options(EncoderOptions::Lzma2(options))
    };
    // The last coder sees plaintext. Keep AES first for both codecs, including the final
    // configuration used to encrypt the header.
    password
        .map(|password| AesEncoderOptions::new(password.into()).into())
        .into_iter()
        .chain([codec])
        .collect()
}

fn nt_time(time: std::io::Result<SystemTime>) -> Option<NtTime> {
    NtTime::try_from(time.ok()?).ok()
}

fn describe(mut entry: ArchiveEntry, metadata: &std::fs::Metadata) -> ArchiveEntry {
    entry.has_windows_attributes = true;
    entry.windows_attributes = FILE_ATTRIBUTE_UNIX_EXTENSION
        | (metadata.permissions().mode() << 16)
        | if metadata.is_dir() { 0x10 } else { 0x20 };
    if let Some(date) = nt_time(metadata.modified()) {
        entry.last_modified_date = date;
        entry.has_last_modified_date = u64::from(date) > 0;
    }
    if let Some(date) = nt_time(metadata.created()) {
        entry.creation_date = date;
        entry.has_creation_date = u64::from(date) > 0;
    }
    if let Some(date) = nt_time(metadata.accessed()) {
        entry.access_date = date;
        entry.has_access_date = u64::from(date) > 0;
    }
    entry
}

fn submit<'env>(
    pipeline: &mut Pipeline<'_, 'env, '_, SevenZMember>,
    path: &Path,
    source: &ArchiveSource,
    password: Option<&str>,
    disk: &'env SourceDisk,
) -> Result<(), ArchiveError> {
    let name = path.to_str().ok_or_else(|| {
        archive_failed(rust_i18n::t!(
            "7z cannot preserve the non-UTF-8 name of %{path}. Use TAR instead.",
            path = path.display()
        ))
    })?;
    let file = match source {
        ArchiveSource::Symlink { .. } => {
            return Err(archive_failed(rust_i18n::t!(
                "7z compression does not support symbolic links: %{path}. Use ZIP or TAR instead.",
                path = path.display()
            )));
        }
        ArchiveSource::Directory(folder) => {
            let metadata = folder.metadata().map_err(|error| io_text(&error))?;
            let entry = describe(ArchiveEntry::new_directory(name), &metadata);
            return pipeline.pass(SevenZMember::Folder(entry));
        }
        ArchiveSource::File(file) => file,
    };
    let metadata = file.metadata().map_err(|error| io_text(&error))?;
    let member = SevenZFile {
        entry: describe(ArchiveEntry::new_file(name), &metadata),
        file: file.try_clone().map_err(|error| io_text(&error))?,
        size: metadata.len(),
        stored: is_incompressible(path),
        methods: Arc::new(member_methods(path, metadata.len(), password)),
    };
    let charge = member.charge(disk);
    if pipeline.limits().allows(charge, member.size, member.stored) {
        pipeline.encode(charge, move |stop| member.encode(disk, stop))
    } else {
        pipeline.pass(SevenZMember::Streamed(member))
    }
}

fn write_member<W: Write + Seek>(
    writer: &mut ArchiveWriter<W>,
    member: SevenZMember,
    progress: &AtomicUsize,
    cancelled: &AtomicBool,
) -> Result<(), ArchiveError> {
    let written = match member {
        SevenZMember::Folder(entry) => {
            return writer
                .push_archive_entry(entry, None::<&[u8]>)
                .map(drop)
                .map_err(|error| archive_failed(sevenz_text(error)));
        }
        SevenZMember::Block(block) => writer.push_prepared_block(block).map(drop),
        SevenZMember::Streamed(member) => {
            let file = BufReader::with_capacity(COPY_BUF, member.file);
            writer.set_content_methods(member.methods.to_vec());
            writer
                .push_archive_entry(member.entry, Some(CompressionIo::new(file, cancelled)))
                .map(drop)
        }
    };
    written.map_err(|error| archive_failed(sevenz_text(error)))?;
    check_archive_cancelled(cancelled)?;
    progress.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

pub(in super::super) fn compress_7z(
    file: impl Write + Seek,
    entries: &[std::path::PathBuf],
    password: Option<&str>,
    progress: &Arc<AtomicUsize>,
    cancelled: &AtomicBool,
) -> Result<(), ArchiveError> {
    compression_result(cancelled, || {
        let output = BufWriter::with_capacity(COPY_BUF, CompressionIo::new(file, cancelled));
        let mut writer = ArchiveWriter::new(output).map_err(sevenz_text)?;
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
        // The header is encrypted with the writer's own methods. Fresh ones keep it from sharing
        // the salt and IV of the last streamed member.
        writer.set_content_methods(member_methods(Path::new(""), LARGEST_DICTIONARY, password));
        writer
            .finish()
            .map_err(|error| archive_failed(io_text(&error)))?;
        Ok(())
    })
}

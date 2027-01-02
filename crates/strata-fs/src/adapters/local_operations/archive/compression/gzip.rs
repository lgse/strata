// SPDX-License-Identifier: MIT

//! Writes one ordinary gzip member whose chunks are deflated on several threads.

#[cfg(test)]
mod tests;

use super::{
    super::{ArchiveError, archive_failed},
    io_text,
    pipeline::{self, Limits, Pipeline, Stop, encode_in_order},
};
use flate2::{Compress, Compression, Crc, FlushCompress};
use std::{
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

const CHUNK: usize = 1 << 20;
/// How far back Deflate can refer.
const WINDOW: usize = 32 << 10;
const MOST_MEMORY: usize = 256 << 20;
/// Deflate, no flags, no modification time, unknown operating system.
const HEADER: [u8; 10] = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
/// An empty final block, because no chunk knows that it is the last one.
const LAST_BLOCK: [u8; 2] = [3, 0];

struct Deflated {
    bytes: Vec<u8>,
    /// Files that are complete once this chunk is written.
    files: usize,
}

impl pipeline::Member for Deflated {
    fn held_bytes(&self) -> usize {
        pipeline::ENTRY_BYTES + self.bytes.capacity()
    }
}

struct ChunkWriter<'pipeline, 'scope, 'env, 'write> {
    pipeline: &'pipeline mut Pipeline<'scope, 'env, 'write, Deflated>,
    level: Compression,
    previous: Arc<Vec<u8>>,
    filling: Vec<u8>,
    checksum: Crc,
    /// Not yet attributed to a chunk.
    files_read: &'pipeline AtomicUsize,
}

impl ChunkWriter<'_, '_, '_, '_> {
    fn submit(&mut self) -> Result<(), ArchiveError> {
        if self.filling.is_empty() {
            return Ok(());
        }
        let chunk = Arc::new(std::mem::replace(
            &mut self.filling,
            Vec::with_capacity(CHUNK),
        ));
        self.checksum.update(&chunk);
        let previous = std::mem::replace(&mut self.previous, chunk.clone());
        let level = self.level;
        let files = self.files_read.swap(0, Ordering::Relaxed);
        self.pipeline
            .encode(3 * CHUNK + pipeline::ENCODER_BYTES, move |stop| {
                let bytes = deflate(&chunk, &previous, level, stop)?;
                Ok(Deflated { bytes, files })
            })
    }
}

impl Write for ChunkWriter<'_, '_, '_, '_> {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let count = buffer.len().min(CHUNK - self.filling.len());
        self.filling.extend_from_slice(&buffer[..count]);
        if self.filling.len() == CHUNK {
            // `encode_in_order` returns the pipeline's own error, so this text is never shown.
            self.submit()
                .map_err(|_| io::Error::other("The archive could not be written"))?;
        }
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Starting from the end of the previous chunk keeps the size close to that of one long stream.
fn deflate(
    chunk: &[u8],
    previous: &[u8],
    level: Compression,
    stop: &Stop<'_>,
) -> Result<Vec<u8>, ArchiveError> {
    stop.check().map_err(|error| io_text(&error))?;
    let failed = |error: &dyn std::fmt::Display| archive_failed(super::encoder_failure(error));
    let mut encoder = Compress::new(level, false);
    if !previous.is_empty() {
        encoder
            .set_dictionary(&previous[previous.len().saturating_sub(WINDOW)..])
            .map_err(|error| failed(&error))?;
    }
    let mut output = Vec::with_capacity(chunk.len() / 2 + 1024);
    loop {
        let read = encoder.total_in() as usize;
        encoder
            .compress_vec(&chunk[read..], &mut output, FlushCompress::Sync)
            .map_err(|error| failed(&error))?;
        // Space left over means that the flush is complete.
        if encoder.total_in() as usize == chunk.len() && output.len() < output.capacity() {
            return Ok(output);
        }
        output.reserve(chunk.len() / 4 + 1024);
    }
}

/// `write_content` counts the files it has read, and `progress` counts them once they are written.
pub(super) fn write_gzip(
    output: &mut impl Write,
    level: Compression,
    progress: &AtomicUsize,
    cancelled: &AtomicBool,
    write_content: impl FnOnce(&mut dyn Write, &AtomicUsize) -> Result<(), ArchiveError>,
) -> Result<(), ArchiveError> {
    output.write_all(&HEADER).map_err(|error| io_text(&error))?;
    let mut trailer = [0; 8];
    let files_read = AtomicUsize::new(0);
    encode_in_order(
        Limits::for_system(MOST_MEMORY),
        cancelled,
        &mut |chunk: Deflated| {
            output
                .write_all(&chunk.bytes)
                .map_err(|error| archive_failed(io_text(&error)))?;
            progress.fetch_add(chunk.files, Ordering::Relaxed);
            Ok(())
        },
        |pipeline| {
            let mut writer = ChunkWriter {
                pipeline,
                level,
                previous: Arc::default(),
                filling: Vec::with_capacity(CHUNK),
                checksum: Crc::new(),
                files_read: &files_read,
            };
            write_content(&mut writer, &files_read)?;
            writer.submit()?;
            trailer[..4].copy_from_slice(&writer.checksum.sum().to_le_bytes());
            trailer[4..].copy_from_slice(&writer.checksum.amount().to_le_bytes());
            Ok(())
        },
    )?;
    output
        .write_all(&LAST_BLOCK)
        .and_then(|()| output.write_all(&trailer))
        .map_err(|error| archive_failed(io_text(&error)))
}

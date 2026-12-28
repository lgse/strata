// SPDX-License-Identifier: MIT

//! Reads one member's file on a worker thread.

use super::{
    super::{
        super::{fs_ops::fs, native_fs::open_local_parent_directory},
        COPY_BUF,
    },
    pipeline::Stop,
};
use std::{
    collections::HashSet,
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    os::fd::AsFd,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

const READ_CHUNK: usize = COPY_BUF;
/// Long enough that a disk spends most of the time reading and not seeking.
const ROTATIONAL_READ_CHUNK: usize = 4 << 20;

/// How workers share the disk that holds the sources.
///
/// The copy engine uses one worker for a rotational disk. Here most of the work is encoding, so
/// all workers stay and only take turns to read.
pub(super) struct SourceDisk {
    turns: Option<Mutex<()>>,
}

impl SourceDisk {
    pub(super) fn of(entries: &[PathBuf]) -> Self {
        let parents: HashSet<&Path> = entries.iter().filter_map(|entry| entry.parent()).collect();
        Self::new(parents.into_iter().any(|parent| {
            open_local_parent_directory(parent)
                .ok()
                .and_then(|parent| fs().rotational(parent.as_fd()))
                == Some(true)
        }))
    }

    fn new(rotational: bool) -> Self {
        Self {
            turns: rotational.then(Mutex::default),
        }
    }

    /// The size of the buffer that a member of `size` bytes is read through.
    pub(super) fn chunk(&self, size: u64) -> usize {
        let chunk = if self.turns.is_some() {
            ROTATIONAL_READ_CHUNK
        } else {
            READ_CHUNK
        };
        // One byte more sees the end of a small file with the same buffer.
        usize::try_from(size.saturating_add(1)).map_or(chunk, |size| size.min(chunk))
    }

    fn turn(&self) -> Option<MutexGuard<'_, ()>> {
        self.turns
            .as_ref()
            .map(|turns| turns.lock().unwrap_or_else(|poison| poison.into_inner()))
    }
}

/// Reads up to the size that memory was reserved for, and fails on a file that has grown past it.
pub(super) struct MemberReader<'a> {
    file: BufReader<&'a File>,
    left: u64,
    outgrown: bool,
    disk: &'a SourceDisk,
    stop: &'a Stop<'a>,
}

impl<'a> MemberReader<'a> {
    pub(super) fn new(file: &'a File, size: u64, disk: &'a SourceDisk, stop: &'a Stop<'a>) -> Self {
        Self {
            file: BufReader::with_capacity(disk.chunk(size), file),
            left: size,
            outgrown: false,
            disk,
            stop,
        }
    }

    pub(super) fn outgrown(&self) -> bool {
        self.outgrown
    }

    /// Copies in whole chunks, on which the output of Deflate depends slightly.
    pub(super) fn copy_to(&mut self, writer: &mut impl Write) -> io::Result<()> {
        loop {
            let chunk = self.chunk()?;
            let count = chunk.len();
            if count == 0 {
                return Ok(());
            }
            writer.write_all(chunk)?;
            self.consume(count);
        }
    }

    fn chunk(&mut self) -> io::Result<&[u8]> {
        let turn = if self.file.buffer().is_empty() {
            self.disk.turn()
        } else {
            None
        };
        self.stop.check()?;
        let chunk = self.file.fill_buf()?;
        drop(turn);
        if chunk.len() as u64 > self.left {
            self.outgrown = true;
            return Err(io::Error::other("The file grew during compression"));
        }
        Ok(chunk)
    }

    fn consume(&mut self, count: usize) {
        self.file.consume(count);
        self.left -= count as u64;
    }
}

impl Read for MemberReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let chunk = self.chunk()?;
        let count = chunk.len().min(buffer.len());
        buffer[..count].copy_from_slice(&chunk[..count]);
        self.consume(count);
        Ok(count)
    }
}

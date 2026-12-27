// SPDX-License-Identifier: MIT

//! Following a growing log in preview: its last window, then whatever is appended.

use std::{
    ffi::OsStr,
    fs::Metadata,
    io::{self, Read, Seek, SeekFrom},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::Duration,
};

use super::{file_activity, normalize_preview_text};

pub const LOG_POLL_INTERVAL: Duration = Duration::from_millis(500);

/// A log file preview follows as it grows, judged by name alone.
pub fn is_log_name(name: &OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("log"))
}

/// A log's last lines, read when following starts or after the file was replaced.
#[derive(Debug, PartialEq, Eq)]
pub struct LogWindow {
    pub text: String,
    /// Earlier lines did not fit the window.
    pub clipped: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LogStep {
    Unchanged,
    Appended(String),
    /// The file was truncated, rotated, or grew by more than a window at once.
    Restarted(LogWindow),
}

#[derive(Debug)]
pub struct LogCursor {
    path: PathBuf,
    window: usize,
    offset: u64,
    identity: (u64, u64),
    /// The start of a UTF-8 sequence the last read cut off.
    carry: Vec<u8>,
}

impl LogCursor {
    /// Reads the last `window` bytes of `path`, starting at a whole line where it can.
    pub fn open(path: &Path, window: usize) -> io::Result<(Self, LogWindow)> {
        let mut cursor = Self {
            path: path.to_owned(),
            window,
            offset: 0,
            identity: (0, 0),
            carry: Vec::new(),
        };
        let shown = cursor.read_window()?;
        Ok((cursor, shown))
    }

    pub fn poll(&mut self) -> io::Result<LogStep> {
        let metadata = std::fs::metadata(&self.path)?;
        let size = metadata.len();
        if identity(&metadata) != self.identity || size < self.offset {
            return self.read_window().map(LogStep::Restarted);
        }
        if size == self.offset {
            return Ok(LogStep::Unchanged);
        }
        if size - self.offset > self.window as u64 {
            return self.read_window().map(LogStep::Restarted);
        }
        let mut file = file_activity::open(&self.path)?;
        file.seek(SeekFrom::Start(self.offset))?;
        let mut bytes = Vec::new();
        file.take(self.window as u64).read_to_end(&mut bytes)?;
        self.offset += bytes.len() as u64;
        let text = self.decode(&bytes);
        Ok(if text.is_empty() {
            LogStep::Unchanged
        } else {
            LogStep::Appended(text)
        })
    }

    fn read_window(&mut self) -> io::Result<LogWindow> {
        let mut file = file_activity::open(&self.path)?;
        let metadata = file.metadata()?;
        let mut mark = Vec::with_capacity(2);
        file.by_ref().take(2).read_to_end(&mut mark)?;
        if matches!(mark[..], [0xFF, 0xFE] | [0xFE, 0xFF]) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "UTF-16 logs are not followed",
            ));
        }
        let start = metadata.len().saturating_sub(self.window as u64);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.take(self.window as u64).read_to_end(&mut bytes)?;
        self.identity = identity(&metadata);
        self.offset = start + bytes.len() as u64;
        self.carry.clear();
        let clipped = start > 0;
        let first_line = if clipped {
            bytes
                .iter()
                .position(|&byte| byte == b'\n')
                .map(|newline| newline + 1)
                .filter(|&line| line < bytes.len())
                .unwrap_or(0)
        } else {
            0
        };
        Ok(LogWindow {
            text: self.decode(&bytes[first_line..]),
            clipped,
        })
    }

    fn decode(&mut self, bytes: &[u8]) -> String {
        self.carry.extend_from_slice(bytes);
        let rest = self.carry.split_off(complete_utf8_len(&self.carry));
        let text = normalize_preview_text(&String::from_utf8_lossy(&self.carry)).into_owned();
        self.carry = rest;
        text
    }
}

fn identity(metadata: &Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

/// The length of `bytes` without a trailing UTF-8 sequence that is still incomplete.
fn complete_utf8_len(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(3) {
        let byte = bytes[bytes.len() - back];
        if byte & 0xC0 == 0x80 {
            continue;
        }
        let needed = match byte {
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            _ => 1,
        };
        return if needed > back {
            bytes.len() - back
        } else {
            bytes.len()
        };
    }
    bytes.len()
}

#[cfg(test)]
mod tests;

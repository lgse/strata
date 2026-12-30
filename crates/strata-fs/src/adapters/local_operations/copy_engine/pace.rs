// SPDX-License-Identifier: MIT

use std::{
    os::fd::BorrowedFd,
    time::{Duration, Instant},
};

use rustix::io::Errno;

use super::{Failure, Mount};
use crate::adapters::local_operations::fs_ops::FsOps;

/// Two windows are the most a file leaves queued, and so what a cancelled copy still waits for.
const LARGEST_WINDOW: u64 = 8 << 20;
const FIRST_WINDOW: u64 = 1 << 20;

/// Longer than a round trip to a distant server, whose windows would otherwise stay small.
const SHORT_WAIT: Duration = Duration::from_millis(250);
const LONG_WAIT: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, Default)]
struct Window {
    start: u64,
    end: u64,
    bytes: u64,
}

/// Reports bytes once the destination has them, where the page cache takes them much faster than
/// the destination does.
pub(super) struct Pace<'a, P> {
    fs: &'a dyn FsOps,
    target: BorrowedFd<'a>,
    paced: bool,
    window: u64,
    filling: Window,
    flying: Option<Window>,
    progress: P,
}

impl<'a, P: FnMut(u64)> Pace<'a, P> {
    pub(super) fn new(
        fs: &'a dyn FsOps,
        mount: &Mount,
        target: BorrowedFd<'a>,
        progress: P,
    ) -> Self {
        Self {
            fs,
            target,
            paced: mount.slow_writeback,
            window: FIRST_WINDOW,
            filling: Window::default(),
            flying: None,
            progress,
        }
    }

    /// The most one call may write between two reports.
    pub(super) fn largest(&self, wanted: usize) -> usize {
        if self.paced {
            usize::try_from(self.window).map_or(wanted, |window| wanted.min(window))
        } else {
            wanted
        }
    }

    /// Counts bytes that needed no writing, such as a clone's or a hole's.
    pub(super) fn skipped(&mut self, bytes: u64) {
        (self.progress)(bytes);
    }

    pub(super) fn wrote(&mut self, offset: u64, bytes: u64) -> Result<(), Failure> {
        if !self.paced {
            (self.progress)(bytes);
            return Ok(());
        }
        if self.filling.bytes == 0 {
            self.filling.start = offset;
        }
        self.filling.end = offset + bytes;
        self.filling.bytes += bytes;
        if self.filling.bytes < self.window {
            return Ok(());
        }
        let filled = std::mem::take(&mut self.filling);
        self.start(filled)?;
        match self.flying.replace(filled) {
            Some(flying) => self.settle(flying),
            None => Ok(()),
        }
    }

    pub(super) fn finish(&mut self) -> Result<(), Failure> {
        let filling = std::mem::take(&mut self.filling);
        // Waiting for each file of a folder full of small ones would cost more than they queue.
        let Some(flying) = self.flying.take() else {
            (self.progress)(filling.bytes);
            return Ok(());
        };
        self.settle(flying)?;
        if filling.bytes > 0 {
            self.settle(filling)?;
        }
        Ok(())
    }

    fn settle(&mut self, written: Window) -> Result<(), Failure> {
        let started = Instant::now();
        if self.paced {
            // Reporting an error clears it, so no later sync or close would fail for it.
            self.write_back(written, true)?;
        }
        let waited = started.elapsed();
        if waited < SHORT_WAIT {
            self.window = (self.window * 2).min(LARGEST_WINDOW);
        } else if waited > LONG_WAIT {
            self.window = (self.window / 2).max(FIRST_WINDOW);
        }
        (self.progress)(written.bytes);
        Ok(())
    }

    fn start(&mut self, window: Window) -> Result<(), Failure> {
        match self.write_back(window, false) {
            Err(Errno::NOSYS) => {
                self.paced = false;
                Ok(())
            }
            started => started.map_err(Failure::Os),
        }
    }

    fn write_back(&self, window: Window, wait: bool) -> Result<(), Errno> {
        let len = window.end - window.start;
        loop {
            match self.fs.write_back(self.target, window.start, len, wait) {
                Err(Errno::INTR) => {}
                done => return done,
            }
        }
    }
}

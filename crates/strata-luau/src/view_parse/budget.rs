// SPDX-License-Identifier: MIT

//! What lowering one plugin result may cost the host.
//!
//! A table referenced from many places is lowered once per reference, so a few hundred bytes of
//! Luau can ask for billions of nodes. Lowering runs after the hook's interrupt is gone, on the
//! Rust heap: neither the VM's memory cap nor its CPU budget bounds it.

use std::cell::Cell;

use crate::error::LuauError;

use super::lower_err;

/// Table fields and array slots one result may have read from it.
pub(crate) const MAX_READS: usize = 1_000_000;
/// String and buffer bytes one result may have copied out of the VM.
pub(crate) const MAX_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Left {
    reads: usize,
    bytes: usize,
}

thread_local! {
    static LEFT: Cell<Option<Left>> = const { Cell::new(None) };
}

/// One plugin result being lowered on this thread.
pub(crate) struct Lowering {
    outer: Option<Left>,
}

impl Lowering {
    pub(crate) fn begin() -> Self {
        let outer = LEFT.replace(Some(Left {
            reads: MAX_READS,
            bytes: MAX_BYTES,
        }));
        Self { outer }
    }
}

impl Drop for Lowering {
    fn drop(&mut self) {
        LEFT.set(self.outer);
    }
}

pub(crate) fn read(path: &str) -> Result<(), LuauError> {
    spend(path, 1, 0)
}

/// Call before copying, so an oversized value is refused instead of allocated.
pub(crate) fn copy(len: usize, path: &str) -> Result<(), LuauError> {
    spend(path, 0, len)
}

fn spend(path: &str, reads: usize, bytes: usize) -> Result<(), LuauError> {
    let Some(left) = LEFT.get() else {
        return Ok(());
    };
    let (Some(reads), Some(bytes)) = (left.reads.checked_sub(reads), left.bytes.checked_sub(bytes))
    else {
        return Err(lower_err(path, "plugin output is too large to display"));
    };
    LEFT.set(Some(Left { reads, bytes }));
    Ok(())
}

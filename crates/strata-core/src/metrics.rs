// SPDX-License-Identifier: MIT

use std::{
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

static STARTED: OnceLock<Instant> = OnceLock::new();
static FIRST_BATCH_RENDERED: AtomicBool = AtomicBool::new(false);

pub fn initialize() {
    let _started = STARTED.set(Instant::now());
}

pub fn mark_window_presented() {
    if let Some(started) = STARTED.get() {
        tracing::info!(
            elapsed_ms = started.elapsed().as_millis() as u64,
            "application window presented"
        );
    }
}

pub fn record_stage(stage: &str, elapsed_ms: u64) {
    tracing::debug!(stage, elapsed_ms, "directory stage completed");
}

/// `applied` is when the rows reached the UI state; the gap ends when their frame was shown.
pub fn mark_batch_rendered(entries: usize, applied: Instant) {
    let present_micros = applied.elapsed().as_micros() as u64;
    tracing::debug!(entries, present_micros, "directory batch rendered");

    if !FIRST_BATCH_RENDERED.swap(true, Ordering::Relaxed)
        && let Some(started) = STARTED.get()
    {
        tracing::info!(
            entries,
            present_micros,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "first directory batch rendered"
        );
    }
}

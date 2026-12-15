// SPDX-License-Identifier: MIT

use std::{sync::OnceLock, time::Instant};

static STARTED: OnceLock<Instant> = OnceLock::new();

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

/// `applied` is when the rows reached the UI state, before their frame was drawn.
pub fn mark_first_batch_rendered(entries: usize, applied: Instant) {
    if let Some(started) = STARTED.get() {
        tracing::info!(
            entries,
            present_micros = applied.elapsed().as_micros() as u64,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "first directory batch rendered"
        );
    }
}

---
id: BRW-VIEW-04
title: "Raising thumbnail_workers mid-load does not wake queued renders, and cross-window follow omits set_worker_limit"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/thumbnails/workers]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-04: Raising `thumbnail_workers` mid-load does not wake queued renders, and cross-window follow omits `set_worker_limit`

## Summary

Increasing **Thumbnail workers** in Settings while thumbnail renders are already queued updates the sandbox's worker limit without calling `thumbnails::start()`, so waiting jobs remain stalled at the old concurrency until an active render finishes. Additionally, when another Strata window changes `thumbnail_workers`, `shell::preferences::follow_another_window()` never updates `browser::set_worker_limit(...)` in the sibling window.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-app/src/settings_dialog/general_more.rs:50-52` updates `prefs.thumbnail_workers = count` and calls `browser::set_worker_limit(count)` directly without invoking `crate::thumbnails::start()`.
  - `crates/strata-app/src/thumbnails/mod.rs:318-327` keeps `fn start()` module-private.
  - `crates/strata-app/src/shell/preferences.rs:149-180` (`follow_another_window`) updates `thumbnails_mut().set_enabled(saved.show_thumbnails)` at lines 165–168 but never calls `set_worker_limit(saved.thumbnail_workers)`.

## Reproduction Steps

1. Set `thumbnail_workers = 1` and open a directory with many slow-to-render media/PDF/RAW files so render jobs queue up behind 1 active worker.
2. Open Settings → General → Performance and raise **Thumbnail workers** from `1` to `4` while the first job is still running.
3. Observe that no additional queued renders start until the single in-flight job finishes.
4. With two Strata windows open, change `thumbnail_workers` in Window B; observe that Window A never applies the new worker limit.

## Expected vs Actual

- **Expected** (`main` `src/ui/thumbnail/jobs.rs:139-142`): Changing `thumbnail_workers` updates `sandbox::browser::set_worker_limit(workers)` and immediately dispatches queued renders up to the new limit; sibling windows apply the updated limit on settings follow.
- **Actual**: Raising the limit does not pump `POOL` in `thumbnails/mod.rs`, and `follow_another_window` omits updating the worker limit altogether.

## Root Cause

- `crates/strata-app/src/settings_dialog/general_more.rs:51-52`: calls `strata_preview::sandbox::browser::set_worker_limit(count)` directly instead of going through a `thumbnails` coordinator that also pumps `POOL`.
- `crates/strata-app/src/thumbnails/mod.rs:318-327`: `start()` is private and only invoked on `submit()`, `read()` completion, and `render()` completion.
- `crates/strata-app/src/shell/preferences.rs:149-180`: `follow_another_window()` does not propagate `saved.thumbnail_workers` to `set_worker_limit`.

## Proposed Fix

- Add `pub(crate) fn set_worker_limit(count: usize)` in `crates/strata-app/src/thumbnails/mod.rs` that calls both `browser::set_worker_limit(count)` and `start()`.
- Call `crate::thumbnails::set_worker_limit(count)` from `crates/strata-app/src/settings_dialog/general_more.rs:52` and `crate::thumbnails::set_worker_limit(saved.thumbnail_workers)` from `crates/strata-app/src/shell/preferences.rs:follow_another_window`.
- Add a unit test in `crates/strata-app/src/thumbnails/tests.rs` verifying that raising the worker limit while active jobs are blocked immediately starts queued renders.

## Resolution

- Added `pub(crate) fn set_worker_limit(count: usize)` in `crates/strata-app/src/thumbnails/mod.rs`, updating `strata_preview::sandbox::browser::set_worker_limit(count)` and immediately calling `start()` to dispatch queued renders up to the new limit.
- Routed `crates/strata-app/src/settings_dialog/general_more.rs` (`workers_field`) and `crates/strata-app/src/shell.rs` (`thumbnail_store`) through `crate::thumbnails::set_worker_limit`.
- Updated `crates/strata-app/src/shell/preferences.rs::follow_another_window` to call `crate::thumbnails::set_worker_limit(saved.thumbnail_workers)`.
- Added behavioral regression tests in `crates/strata-app/src/thumbnails/tests.rs`, `crates/strata-app/src/shell/preferences/tests.rs`, and `crates/strata-app/src/settings_dialog/general_more/tests.rs`.

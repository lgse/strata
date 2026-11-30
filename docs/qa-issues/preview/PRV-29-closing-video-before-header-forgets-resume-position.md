---
id: PRV-29
title: "Closing a video before its decoder header arrives forgets its remembered resume position"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [preview/preview-panel/media, preview/preview-panel/media/video]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-29: Closing a video before its decoder header arrives forgets its remembered resume position

## Summary

This existing `main` bug (known gap `#186` in `features/preview/preview-panel/media/index.md`) is still present in `strata-next`: if a user reopens a partially-watched video that has a saved resume position and immediately navigates away or closes the preview before the sandboxed FFmpeg decoder delivers `Event::Prepared`, `MediaStream::close()` sees `self.has_video() == false` and calls `positions::forget(&path)`, wiping out the previously remembered resume position.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-app/src/preview/media/stream.rs:976-994` (`MediaStream::close`):
  ```rust
  if self.has_video() && partway {
      positions::remember(path, self.position_us);
  } else if self.start_requested && self.has_video() {
      positions::remember(path, 0);
  } else {
      positions::forget(&path);
  }
  ```
  When `self.header` is still `None`, `self.has_video()` returns `false`, unconditionally entering `else { positions::forget(&path); }`.

## Reproduction Steps

1. Preview a video (`clip.mp4`), seek partway through (past `positions::RESTORE_MIN_US`), and close the preview so its resume position is stored in `positions`.
2. Re-select `clip.mp4` and immediately press `Down`/`Up` or `Space` (before the sandboxed FFmpeg helper delivers `Event::Prepared`).
3. Re-select `clip.mp4` again and wait for it to prepare.

## Expected vs Actual

- **Expected**: Closing or navigating away before the decoder finishes preparing leaves the previously saved resume position untouched, so reopening `clip.mp4` resumes where the user left off.
- **Actual**: `MediaStream::close()` calls `positions::forget(&path)` because `self.header` is `None` (`self.has_video() == false`), permanently erasing the saved resume position and restarting from the beginning next time.

## Root Cause

- `crates/strata-app/src/preview/media/stream.rs:976-994` (`MediaStream::close`) does not check `if self.header.is_none() { return; }` before updating `positions`.
- Reference `main`: `src/ui/media/playback.rs` (known gap `lgse/strata#186`).

## Proposed Fix

1. In `crates/strata-app/src/preview/media/stream.rs:983`, return early before touching `positions` whenever `self.header.is_none()` (the stream never finished preparing, so no meaningful playback position was established).
2. Add a unit test in `crates/strata-app/src/preview/media/` pre-seeding a remembered position for a video path, opening a `MediaStream`, calling `close()` before `Event::Prepared`, and asserting `positions` still holds the saved timestamp.

## Resolution

Updated `Stream::close` in `crates/strata-app/src/preview/media/stream.rs` to return early before modifying `positions` when `self.header` is `None`, after shutting down the decoder pump, audio output, and buffers. Added unit tests in `crates/strata-app/src/preview/media/stream/tests.rs` verifying pre-header closes preserve remembered resume positions and post-header closes retain existing remember/forget semantics.

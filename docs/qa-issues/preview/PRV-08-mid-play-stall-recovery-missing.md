---
id: PRV-08
title: "Mid-play stall and frozen audio-clock recovery (up to 3 restarts) is missing"
status: open
severity: P1
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/media]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-08: Mid-play stall and frozen audio-clock recovery (up to 3 restarts) is missing

## Summary

In `main`, if an actively playing media stream stalls mid-playback (either due to a mid-stream decoder error or a frozen audio clock after playback has begun), the player automatically restarts the decoder from the current playhead position up to 3 consecutive times (`MAX_STALL_RECOVERIES = 3`) before surfacing an error. On `strata-next`, any mid-stream `Event::Failed` immediately terminates playback with a fatal error and zero retries, and there is no frozen-clock stall watchdog.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/preview/media/stream.rs:631-653,960-974`: `receive` maps `Event::Failed(error) => self.fail(error)` unconditionally (line `646`), which immediately sets `self.error = Some(StreamError::Fatal(error))` (line `973`) and tears down the player with zero recovery attempts; `advance()` (`stream.rs:500-523`) has no watchdog detecting a frozen playback/audio clock.

## Reproduction Steps

1. Start playing a video or audio preview so `first_frame == true` and playback advances past the start.
2. Trigger a transient mid-stream failure (e.g., sandboxed FFmpeg helper dies mid-stream, remote/FUSE I/O hiccup, or PipeWire/PulseAudio sink stall freezing the audio clock).
3. Observe the preview player behavior.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/media/playback.rs:20,489,570`, `MAX_STALL_RECOVERIES = 3`), a mid-play decoder failure or frozen audio clock restarts the decoder from the current `position_us` up to 3 consecutive times (resetting the counter once healthy playback progress resumes), only showing a fatal error if recovery fails a 4th consecutive time.
- **Actual**: The very first mid-stream `Event::Failed` enters `StreamError::Fatal`, stops playback permanently, and displays `"Unable to play this media preview: …"`; a frozen audio clock stalls silently forever.

## Root Cause

- `crates/strata-app/src/preview/media/stream.rs:646` calls `self.fail(error)` for all `Event::Failed` events without checking whether playback had already started (`self.first_frame` / `self.playing`) or tracking consecutive recovery attempts.
- `crates/strata-app/src/preview/media/stream.rs:500-523` (`advance`) lacks a stall watchdog comparing wall-clock elapsed time against audio/video playhead advancement while `self.playing` is true.
- Reference `main`: `src/ui/media/playback.rs:20,489,570`.

## Proposed Fix

1. Add `stall_recoveries: u8` (capped at `MAX_STALL_RECOVERIES = 3`) and last-progress tracking `(last_progress_pos_us, last_progress_now)` to `MediaStream` in `crates/strata-app/src/preview/media/stream.rs`.
2. Reset `stall_recoveries = 0` whenever playback makes clean forward progress (new decoded frame/audio advance).
3. On mid-play `Event::Failed` (when `self.first_frame && self.playing` and `stall_recoveries < MAX_STALL_RECOVERIES`), increment `stall_recoveries`, capture `self.position_us`, and call `self.restart_at(self.position_us)` instead of `self.fail(error)`.
4. Add a stall watchdog check in `advance()` when `self.playing` and playhead has not advanced for the stall threshold, triggering the same capped restart-from-playhead path.
5. Add unit tests injecting mid-play `Event::Failed` and frozen-clock ticks, asserting automatic recovery on attempts 1–3 and `StreamError::Fatal` on attempt 4.

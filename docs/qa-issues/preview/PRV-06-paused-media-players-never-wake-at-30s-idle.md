---
id: PRV-06
title: "Paused media players never wake at 30 s to release their FFmpeg decoder and worker slot"
status: fixed
severity: P1
area: preview
source_pass: pass1
category: "Rune Bug"
feature_nodes: [preview/preview-panel/media]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-06: Paused media players never wake at 30 s to release their FFmpeg decoder and worker slot

## Summary

Strata caps concurrent sandboxed FFmpeg media decoders to 4 global worker slots and is supposed to tear down a paused player's decoder after 30 seconds of idle time (`PAUSED_IDLE`) while preserving its last displayed frame. On `strata-next`, `MediaStream::release_idle()` never schedules a wakeup timer (`tx.wake_after(...)`), so a paused player stops ticking and holds its FFmpeg process and global worker slot indefinitely.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/preview/media/stream.rs:506,525-567`:
  - `settle_resize(&mut self, tx: &mut Tx)` (lines `525-536`) schedules `tx.wake_after(Duration::from_secs_f64(remaining))`.
  - `release_idle(&mut self)` (lines `553-567`) does not even take `tx: &mut Tx` and never schedules a wake for `PAUSED_IDLE - (self.now - at)`.
  - Verified independently against Rune that `Tx::wake_after(Duration::from_secs(30))` works while idle/paused — this is strictly a Strata-side omission.

## Reproduction Steps

1. Open a video or audio preview with autoplay off (or play briefly and pause) so the first frame is shown and `paused_at` is set.
2. Leave the window completely idle (no pointer motion, key presses, or resize events) for more than 30 seconds.
3. Inspect running sandboxed FFmpeg helper processes (or open 4 paused previews across windows and attempt to preview a 5th media file).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/media/playback.rs`), after 30 seconds of being paused with no further user input, the player wakes automatically, releases its sandboxed FFmpeg decoder and worker slot (`dormant = true`), logs `"sandboxed media paused worker released"`, and keeps the last video frame visible.
- **Actual**: Once paused and UI transitions settle, `MediaState::needs_tick()` (`crates/strata-components/src/media_player/state.rs:536-538`) stops requesting ticks and `MediaStream::advance()` is never called again, so the decoder worker remains pinned indefinitely.

## Root Cause

- `crates/strata-app/src/preview/media/stream.rs:506,545-567`: `advance()` calls `self.release_idle()` without passing `tx`. When `!self.playing && self.first_frame && !self.dormant` and `self.paused_at` is `Some(at)` with `elapsed < PAUSED_IDLE`, nothing calls `tx.wake_after(Duration::from_secs_f64(PAUSED_IDLE - elapsed))`.
- Reference `main`: `src/ui/media/playback.rs` (30 s idle release timer).

## Proposed Fix

1. Change `MediaStream::release_idle(&mut self)` in `crates/strata-app/src/preview/media/stream.rs:553` to take `tx: &mut Tx`.
2. When `!self.playing && self.first_frame && !self.dormant`, if `let Some(at) = self.paused_at`:
   - If `self.now - at >= PAUSED_IDLE`, release the pump/audio worker as today.
   - Otherwise, compute `remaining = PAUSED_IDLE - (self.now - at)` and call `tx.wake_after(Duration::from_secs_f64(remaining))` (taking care to only schedule once per pause epoch or letting Rune coalesce the wake deadline).
3. Add a unit/offscreen test in `crates/strata-app/src/preview/media/` pausing a prepared player, verifying a 30 s wake is scheduled, advancing the clock by 30 s with no UI events, and asserting `dormant == true` while the last frame remains intact.

## Resolution

Updated `Stream::release_idle` in `crates/strata-app/src/preview/media/stream.rs` to accept `tx: &mut Tx`, arm a single `tx.wake_after(Duration::from_secs_f64(remaining))` per pause timestamp while a paused player holds a live worker (`!playing && first_frame && !dormant && !ended`), and release the worker when `remaining <= 1e-6` while preserving the last video frame. Added offscreen regression tests in `crates/strata-app/src/preview/media/stream/tests.rs` covering paused video release and resume, paused audio worker/sink release, and ended playback not arming a spurious idle timer.

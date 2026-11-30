---
id: PRV-15
title: "Video stand-in poster (dimmed thumbnail or cached storyboard cell on resume) is never populated"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/media/video]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-15: Video stand-in poster (dimmed thumbnail or cached storyboard cell on resume) is never populated

## Summary

While waiting for the sandboxed FFmpeg video decoder to deliver its first decoded frame, `main` shows a dimmed stand-in poster (either the cached browser thumbnail or the nearest cached storyboard frame when resuming a partially-watched video). Although `strata-components`' `MediaState::set_poster` already implements poster rendering, `strata-app` never calls it, leaving the video frame blank until the first decoded frame arrives.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified via `rg set_poster` across `crates/strata-app` (0 matches); `crates/strata-components/src/media_player/state.rs:349` exposes `pub fn set_poster(&mut self, poster: Option<Pixels>, aspect: Option<f32>)`, while `crates/strata-app/src/preview/media/mod.rs:150-210` (`ready`) never populates it.

## Reproduction Steps

1. Browse a folder containing a video file whose thumbnail is already cached (or a video with a remembered resume position and cached storyboard).
2. Open the video in the preview panel (especially on a slow/remote filesystem or under CPU load where the first sandboxed FFmpeg frame takes >100 ms to arrive).
3. Observe the video frame area prior to the first decoded frame.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/video/frame.rs`, `features/preview/preview-panel/media/video.md`), the video frame immediately displays a dimmed stand-in poster (cached thumbnail, or nearest cached storyboard cell when resuming from a saved position) until the first decoded frame replaces it.
- **Actual**: The video frame remains blank/empty until the sandboxed FFmpeg worker finishes preparing and delivers frame 1.

## Root Cause

- `crates/strata-components/src/media_player/state.rs:349` implements `MediaState::set_poster(Option<Pixels>, Option<f32>)`.
- `crates/strata-app/src/preview/media/mod.rs:150-210` (`ready`) never looks up cached thumbnails or cached storyboard frames and never calls `viewer.state.set_poster(...)`.
- Reference `main`: `src/ui/preview/video/frame.rs`.

## Proposed Fix

1. In `crates/strata-app/src/preview/media/mod.rs::ready`, when `family == Some(Family::Video)`:
   - Check if a saved resume position exists and a cached storyboard strip is already available on disk/memory; if so, extract and upload the nearest storyboard cell.
   - Otherwise look up any cached browser thumbnail for the video entry (via `app.thumbnails` / thumbnail cache).
   - Call `viewer.state.set_poster(Some(pixels), aspect)` so the dimmed stand-in displays immediately until the first real frame arrives.
2. Clear or replace the poster once the first decoded video frame renders.
3. Add an offscreen/unit test opening a video with a pre-populated thumbnail cache while delaying the first decoded frame and asserting `MediaState` holds the stand-in poster before frame 1 arrives.

## Resolution

- Added synchronous in-memory lookup `ThumbnailStore::ready_pixels` and `strata_app::thumbnails::cached` (no disk I/O, no entry allocation, and respects disabled thumbnails).
- Populated `MediaState::set_poster` in `crates/strata-app/src/preview/media/mod.rs::ready` for video previews (`Family::Video` only), preferring the nearest cached storyboard cell when resuming past the first second (`positions::resume`) and otherwise falling back to the cached browser thumbnail (or probed aspect when no image is cached).
- Updated `MediaState` to clear the stand-in poster once the stand-in retires after the first decoded frame or when a decode error is set, and exposed `poster`, `aspect`, and `stand_in_shown` accessors.
- Added behavioral regression tests in `crates/strata-app/src/preview/tests/media_poster.rs`, `crates/strata-components/src/media_player/tests.rs`, and `crates/strata-components/src/thumbnails/tests.rs`.

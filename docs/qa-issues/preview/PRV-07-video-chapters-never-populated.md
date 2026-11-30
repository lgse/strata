---
id: PRV-07
title: "Video chapters are never populated in the timeline or hover bubble"
status: fixed
severity: P1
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

# PRV-07: Video chapters are never populated in the timeline or hover bubble

## Summary

Multi-chapter video files (such as `.mkv` or `.mp4` with chapter metadata) display no chapter markers on the playback timeline and no chapter titles in the seek-bar hover bubble on `strata-next`, even though both the sandboxed `ffprobe` metadata parser and `strata-components`' `MediaPlayer` already implement full chapter support.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified via `rg set_chapters` across `crates/strata-app` (0 matches) and reading `crates/strata-app/src/preview/media/details.rs:62-89`: `video_details(metadata, sidecar_captions)` maps `dimensions`, codecs, frame rate, and subtitles from `MediaMetadata`, completely ignoring `metadata.chapters`, while `crates/strata-components/src/media_player/state.rs:302` exposes `MediaState::set_chapters(&mut self, chapters: Vec<Chapter>)`.

## Reproduction Steps

1. Preview a multi-chapter `.mp4` or `.mkv` file containing embedded chapter markers.
2. Wait for the video details probe (`ffprobe`) to complete (badges such as resolution/codec appear).
3. Inspect the seek timeline for chapter tick marks and hover along the timeline to inspect the hover preview bubble.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/video/details.rs`, `src/ui/preview/video/timeline.rs`), chapter markers extracted by `ffprobe` render as tick marks along the video timeline, and hovering over a segment displays that chapter's title inside the timeline hover bubble.
- **Actual**: Zero chapter ticks appear on the timeline and hover bubbles show only timestamps because `MediaState::set_chapters` is never called.

## Root Cause

- `crates/strata-preview/src/sandbox/metadata.rs` extracts `MediaMetadata.chapters` from `ffprobe`.
- `crates/strata-components/src/media_player/state.rs:302` implements `MediaState::set_chapters` and timeline/bubble chapter rendering.
- `crates/strata-app/src/preview/media/details.rs:62-89` (`probe` / `video_details`) drops `metadata.chapters` when returning `VideoDetails`, and `crates/strata-app/src/preview/media/mod.rs` (`detailed`) never calls `media.state.set_chapters(...)`.
- Reference `main`: `src/ui/preview/video/details.rs` and `src/ui/preview/video/timeline.rs`.

## Proposed Fix

1. Extend the details payload returned by `crates/strata-app/src/preview/media/details.rs` to carry `chapters: Vec<Chapter>` mapped from `metadata.chapters` (converting start times and titles into `strata_components::media_player::Chapter`).
2. In `crates/strata-app/src/preview/media/mod.rs` (when details arrive in `detailed`), call `media.state.set_chapters(chapters)`.
3. Add a unit/offscreen test feeding a multi-chapter `MediaMetadata` JSON payload into `details` and asserting `media.state` populates chapters and renders ticks/titles in the timeline hover bubble.

## Resolution

- Extended `crates/strata-app/src/preview/media/details.rs` so the video metadata probe maps `MediaMetadata.chapters` into sorted `strata_components::media_player::Chapter` entries (safely converting timestamps with `Duration::try_from_secs_f64`) and returns them alongside `Details`.
- Wired `crates/strata-app/src/preview/media/mod.rs` (`detailed`) to call `media.state.set_chapters(probed.chapters)` when probe results arrive.
- Aligned `strata-components` (`media_player`) chapter rendering with `main`: sorted chapters on `MediaState::set_chapters` with generation tracking for rebuild detection, skipped tick marks at `start == 0` in the timeline so ticks mark chapter boundaries after the beginning, and omitted the `· ` separator in the hover bubble for untitled chapters.
- Added unit tests in `crates/strata-app/src/preview/media/details/tests.rs`, component tests in `crates/strata-components/src/media_player/tests.rs`, and an end-to-end offscreen preview test in `crates/strata-app/src/preview/tests/media.rs`.

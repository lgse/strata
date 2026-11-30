---
id: PRV-17
title: "Live cross-window synchronization of preview volume and mute is missing"
status: fixed
severity: P2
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

# PRV-17: Live cross-window synchronization of preview volume and mute is missing

## Summary

Preview volume and mute preferences are read only when constructing a new `MediaViewer` and written back on local edits, but never pushed into already-open players in other windows when preferences change. Adjusting volume or mute in Window A leaves an open media preview in Window B stale until a new file is loaded.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/preview/mod.rs:168-176` (`sync_preferences` updates `set_wrap`, `set_media_backend`, `refresh_header`, and `sync_theme`, but never pushes `prefs.preview_volume` / `prefs.preview_muted` into `app.preview.viewer`) and `crates/strata-app/src/preview/media/mod.rs:125-126,584-587` (reads prefs only on `Opening::of` and writes on `MediaIntent::SetVolume`).

## Reproduction Steps

1. Open two Strata windows (Window A and Window B) and open a video or audio preview in both windows.
2. In Window A, drag the volume slider or click the Mute button (`Ctrl+Alt+M`).
3. Observe Window B's volume slider, mute icon, and active audio output.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preferences.rs`), changing `preview_volume` or `preview_muted` in Window A immediately updates the volume slider, mute state, and audio output of any open media player in Window B.
- **Actual**: Window B retains its previous volume and mute state until another media file is opened.

## Root Cause

- `crates/strata-app/src/preview/mod.rs:168-176` (`sync_preferences`) does not forward `prefs.preview_volume as f32` and `prefs.preview_muted` to `Viewer::Media`.
- Reference `main`: `src/ui/preferences.rs` (broadcasting `preview_volume` and `preview_muted` to all open players).

## Proposed Fix

1. Add a `sync_audio(&mut self, volume: f32, muted: bool)` method on `MediaViewer` (and `Viewer`) that updates `media.state.set_volume(volume, muted)` and `media.stream.set_audio(volume, muted)` without emitting `MediaIntent::SetVolume` (avoiding preference write-back loops).
2. Call `app.preview.viewer.sync_audio(prefs.preview_volume as f32, prefs.preview_muted)` inside `crates/strata-app/src/preview/mod.rs::sync_preferences` (lines `168-176`).
3. Add a two-window unit/integration test changing volume and mute in window 1 and asserting window 2's `MediaState` and `MediaStream` update immediately without re-writing preferences.

## Resolution

- Added `MediaViewer::sync_audio(volume, muted) -> bool` and `Viewer::sync_audio(volume, muted) -> bool` (backed by `Stream::set_audio(volume, muted) -> bool`) to update `MediaState` and live or opening `Stream` audio levels without emitting `MediaIntent::SetVolume`.
- Wired `preview::sync_preferences` to call `app.preview.viewer.sync_audio(prefs.preview_volume as f32, prefs.preview_muted)` and return whether preview audio or theme state changed, waking Rune in `shell::sync_live_preferences` so sibling windows immediately redraw the volume slider and mute icon.
- Added two-window regression tests in `crates/strata-app/src/preview/tests/media_audio_sync.rs` covering live volume/mute sync without preference write-back, mid-open stream inheritance before `AudioOutput` opens, and parked tab reloads.

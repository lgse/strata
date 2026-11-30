---
id: PRV-22
title: "Pre-stream audio/video load failures drop Previous/Next navigation controls"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/media/audio, preview/preview-panel/media/video]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-22: Pre-stream audio/video load failures drop Previous/Next navigation controls

## Summary

When an audio or video file fails *after* `SandboxedMedia` staging succeeds (during FFmpeg decode), `strata-next` displays the error inside `MediaPlayer` so the Previous and Next transport buttons remain available to step past the broken file. However, when a media file fails *before* streaming starts (such as a staging, permission, or unsupported remote media error in `load::render_failed`), `strata-next` replaces the viewer with a plain `Viewer::Message` card that drops the Previous/Next controls completely.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-app/src/preview/load.rs:435-453`: `render_failed` unconditionally assigns `app.preview.viewer = Viewer::Message { ... }` without checking whether `entry` is an audio or video file (contrasting with `main`'s `src/ui/preview/loading.rs:266-268`).

## Reproduction Steps

1. Place multiple audio or video files in a folder (e.g., `01_ok.mp4`, `02_unreadable.mp4` with `chmod 000` or an unsupported remote staging error, `03_ok.mp4`).
2. Preview `01_ok.mp4` and click **Next video** to advance to `02_unreadable.mp4`.
3. Observe the preview body once `02_unreadable.mp4` fails to load before streaming starts.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/loading.rs:266-268`), a pre-stream failure on an audio or video file renders the error inside the audio/video `MediaPlayer` shell with the file's listing position and Previous/Next buttons intact so the user can step past the unreadable item.
- **Actual**: `load::render_failed` mounts a plain `Viewer::Message` card with no Previous/Next buttons, breaking sequential media browsing.

## Root Cause

- `crates/strata-app/src/preview/load.rs:446-452` (`render_failed`) does not distinguish audio/video entries from other preview families and always constructs `Viewer::Message`.
- Reference `main`: `src/ui/preview/loading.rs:266-268`.

## Proposed Fix

1. Add a helper `media::failed(app, entry, family, message)` in `crates/strata-app/src/preview/media/mod.rs` that constructs a `MediaViewer` (or lightweight failed `MediaState`) already in its error state (`state.set_error(...)`) with `state.set_listing(position, previous, next)` populated from `place(app, Some(family), &entry.location)`.
2. In `crates/strata-app/src/preview/load.rs:446-452`, when `sequence::entry_family(entry)` (or MIME family) is `Some(Family::Audio | Family::Video)`, mount that failed `MediaViewer` instead of `Viewer::Message`.
3. Add a unit/offscreen test triggering a pre-stream load failure on an audio/video file inside a 3-file folder and asserting `preview-media-previous` and `preview-media-next` remain rendered and clickable.

## Resolution

- Added `media::failed(app, entry, family, message, tx)` in `crates/strata-app/src/preview/media/mod.rs` to mount a `MediaViewer` with `stream: None` (no decoder spawned), `Details::Failed`, `MediaError` populated with `"Preview unavailable"` and `tr(message)`, live `MediaKeys`, and listing position/Previous/Next state from `place(app, Some(family), &entry.location)`.
- Updated `MediaViewer` and `media::poll` to handle `stream: Option<Stream>` via a static `FailedClock` so `refresh_listing`, live keymap sync, volume changes, and Previous/Next stepping (both buttons and keyboard shortcuts) keep working on failed audio/video items.
- Exposed `sequence::named_family` and kept the current audio/video anchor in `sequence::listing` even when metadata probing marked its duration unavailable (such as unreadable `chmod 000` files).
- Routed pre-stream audio/video failures in `crates/strata-app/src/preview/load.rs` (`render_failed`) and `PreviewContent::Media` fallbacks in `crates/strata-app/src/preview/pictures.rs` to `media::failed`, while keeping animated images and non-media failures on `Viewer::Message`.
- Added behavioral regression tests in `crates/strata-app/src/preview/tests/media_failure.rs` and unit coverage in `crates/strata-app/src/preview/media/sequence/tests.rs`.

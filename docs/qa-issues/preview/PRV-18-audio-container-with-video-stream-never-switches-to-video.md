---
id: PRV-18
title: "Audio-typed container carrying a real video stream never switches to the Video view"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/media/audio]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-18: Audio-typed container carrying a real video stream never switches to the Video view

## Summary

Media containers classified with an audio extension or MIME type (such as `.ogg` containing Ogg Theora video, or `.m4a` carrying a video track) never switch from the Audio player UI to the Video player UI on `strata-next`. Because `media.audio_only = true` is hardcoded up front for `Family::Audio`, the decoder never decodes the video stream and the viewer never promotes `MediaKind::Audio` to `MediaKind::Video`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/preview/media/mod.rs:157-158,219-242` (`media.audio_only = family == Some(Family::Audio);` is forced unconditionally before opening the stream) and `crates/strata-app/src/preview/media/stream.rs:655-675` (`prepared()` never signals a promotion from `MediaKind::Audio` to `MediaKind::Video`).

## Reproduction Steps

1. Place an `.ogg` file containing an Ogg Theora video stream (or another audio-MIME container with a real non-attached-picture video track) in a test folder.
2. Preview the file in Strata.
3. Observe whether the preview switches to the Video player displaying the video frames.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/media_render.rs:51,108-118`, `watch_for_video`), if an audio-classified container turns out on prepare to contain a real video stream (`has_video()`, excluding static attached cover art), the preview automatically promotes from the Audio view to the Video view and renders the video track.
- **Actual**: `media.audio_only = true` suppresses video decoding from the start, so the file stays permanently in the Audio view with no video frames shown.

## Root Cause

- `crates/strata-app/src/preview/media/mod.rs:158` sets `media.audio_only = family == Some(Family::Audio)` unconditionally before probing stream tracks.
- `crates/strata-app/src/preview/media/mod.rs` has no promotion handler (analogous to `main`'s `watch_for_video`) to switch `MediaState` from `MediaKind::Audio` to `MediaKind::Video` (and load video details/storyboard) when `Event::Prepared` reports `header.width > 0`.
- Reference `main`: `src/ui/preview/media_render.rs:51,108-118`.

## Proposed Fix

1. Do not force `media.audio_only = true` for container formats that can legally carry video tracks (such as `.ogg`/`.oga`/`audio/ogg`, `.mp4`/`.m4a`, `.webm`/`.mka`), or let the sandboxed media decoder report non-attached-picture video streams (`header.width > 0`) in `Event::Prepared`.
2. When `Event::Prepared(header)` arrives with `header.width > 0` for a `MediaKind::Audio` viewer in `crates/strata-app/src/preview/media/mod.rs`, promote the viewer to `MediaKind::Video`, clear audio-only spectrum/artwork state, and start video details loading.
3. Add a unit/integration test using an Ogg Theora `.ogg` fixture asserting the viewer promotes from Audio to Video upon prepare.

## Resolution

- Kept `audio_only = true` (`ProbeMode::SkipArtwork`) on initial audio-classified probes so static attached cover art (`attached_pic == 1`) continues to be ignored while real non-attached-picture video streams (`header.width > 0`) are probed and decoded.
- Added `MediaState::promote_to_video` (and tracked `kind` in `Shown`) in `crates/strata-components/src/media_player/state.rs` to switch an audio-classified clip to `MediaKind::Video` without resetting playback, clearing audio-only artwork, tags, disc offset, and spectrum state and preparing video details/storyboard state.
- Added `Stream::promote_to_video` and promotion handling in `crates/strata-app/src/preview/media/mod.rs` when `Event::Prepared` reports a video track on a `Family::Audio` viewer: switches `family` to `Family::Video`, cancels/drops audio details and spectrum state, clears `audio_only` and PCM history on the stream, restores cached storyboard if present, starts video metadata/chapters loading, refreshes the listing position, and transfers keyboard focus to the video frame if the audio root was focused.
- Added unit and offscreen tests covering Ogg Theora video decoding vs Ogg Vorbis embedded cover art (`crates/strata-preview/src/sandbox_helper/media/tests/audio.rs`), component promotion (`crates/strata-components/src/media_player/tests.rs`), and end-to-end preview promotion vs pure-audio retention (`crates/strata-app/src/preview/tests/media_promotion.rs`).

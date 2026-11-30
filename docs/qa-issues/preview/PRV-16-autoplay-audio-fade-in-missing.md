---
id: PRV-16
title: "Autoplay audio fade-in (1 s video / 0.5 s audio) is missing"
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

# PRV-16: Autoplay audio fade-in (1 s video / 0.5 s audio) is missing

## Summary

In `main`, autoplaying an unmuted video or audio clip of at least 10 seconds smoothly ramps audio gain from 0 to the saved volume over 1.0 s (video) or 0.5 s (audio) to prevent startling volume bursts when stepping through files. On `strata-next`, autoplayed clips start immediately at full saved volume with no gain ramp.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified via `rg "ease_in|fade_in|ramp"` across `crates/strata-app/src/preview/media/` and `crates/strata-components/src/media_player/` (0 matches), and reading `crates/strata-app/src/preview/media/mod.rs:139-147,179-183` where `open_stream` immediately calls `stream.set_audio(opening.volume, opening.muted)` and `stream.play(now)` with no fade-in envelope.

## Reproduction Steps

1. Enable **Autoplay** in Preferences and ensure preview audio is unmuted at moderate/high volume.
2. Select an unmuted video or audio file whose duration is at least 10 seconds with loud audio at the start.
3. Observe audio output gain during the first 1.0 s (video) or 0.5 s (audio).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/ease_in.rs`, `src/ui/preview/media_render.rs:66,142`), autoplaying an unmuted clip with duration >= 10 s eases audio gain from 0 to target volume over 1.0 s (video) or 0.5 s (audio), skipping the ramp for manual Play, manual seek, short clips (< 10 s), or immediate user volume adjustments.
- **Actual**: Audio starts instantaneously at full `opening.volume` on autoplay.

## Root Cause

- `main`'s `src/ui/preview/ease_in.rs` and its integration in `src/ui/preview/media_render.rs:66,142` were not ported to `crates/strata-app/src/preview/media/stream.rs`.
- `crates/strata-app/src/preview/media/mod.rs:145` passes static `opening.volume` into `Stream::set_audio` without distinguishing autoplay starts from manual Play.

## Proposed Fix

1. Port `main`'s ease-in envelope (`src/ui/preview/ease_in.rs`) into `crates/strata-app/src/preview/media/stream.rs` (or a small `ease_in.rs` submodule).
2. Arm the ramp (1.0 s for video, 0.5 s for audio) only when autoplay starts an unmuted clip whose known duration is `>= 10 s`, updating `AudioOutput` effective gain smoothly during `advance()` while keeping the UI volume slider displaying the target volume.
3. Cancel the ramp immediately (snapping to target gain) on manual seek, manual pause/play, or explicit volume/mute edits.
4. Add unit tests verifying effective output gain across `[0.0, 1.0]` s for video and `[0.0, 0.5]` s for audio, plus bypass on `< 10 s` clips, manual Play, and manual seek/volume change.

## Resolution

Ported `main`'s autoplay audio ease-in envelope (`crates/strata-app/src/preview/media/ease_in.rs`) and integrated it into `Stream` and `MediaViewer` (`crates/strata-app/src/preview/media/{stream.rs,mod.rs}`):

- Arms a squared-smoothstep gain ramp (`1.0 s` for video, `0.5 s` for audio) only when autoplay starts an unmuted clip (skipping manual Play, muted playback, animations, handoffs, and continuous next/previous stepping).
- Settles the armed ramp on `Event::Prepared` before opening `AudioOutput`, bypassing clips with known duration `< 10 s` or no audio track while keeping `>= 10 s` and unknown-duration clips silent until playback begins.
- Drives effective `AudioOutput` gain smoothly during `Stream::advance()` without altering `MediaState` slider volume or saved preferences.
- Immediately cancels the ramp and snaps output gain to target volume on manual seek, manual pause/play, local or cross-window volume/mute edits, and stalled-playback recovery restarts.
- Added unit and integration tests in `ease_in/tests.rs`, `stream/tests.rs`, and `preview/tests/media_audio_sync.rs`.

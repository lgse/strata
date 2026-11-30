---
id: PRV-05
title: "Video position handoff (mpv/VLC/Celluloid/MPlayer) and double-click autoplay hold are unwired"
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

# PRV-05: Video position handoff (mpv/VLC/Celluloid/MPlayer) and double-click autoplay hold are unwired

## Summary

Although `strata-app` already implements `open_location_at(..., Option<Duration>)` with `--start`/`--start-time`/`-ss` arguments for `mpv`, `VLC`, `Celluloid`, and `MPlayer`, and `MediaState` emits `MediaIntent::HandOff { at }`, the timestamp is discarded when launching an external player. In addition, activating a video from the listing (double-click or `Enter`) never pauses the preview, extracts its playhead, or holds autoplay while the video is still loading.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in:
  - `crates/strata-app/src/preview/media/mod.rs:589`: `MediaIntent::HandOff { .. } => super::open_current(app),` discards `at`.
  - `crates/strata-app/src/open_with.rs:119`: `launch::open_location_at(app, &location, None);` unconditionally passes `None`.
  - `crates/strata-app/src/preview/mod.rs:573-582`: `open_current` calls `app.browser.open_location(location)` with no playback handoff timestamp or pause/autoplay-hold hook.

## Reproduction Steps

1. Configure `mpv`, `VLC`, `Celluloid`, or `MPlayer` as the default video player.
2. Preview a video file, seek to mid-playback (for example, `0:30`), and either double-click the video frame, click **Open in default application** in the preview header, or double-click / press `Enter` on the video row in the file listing.
3. Observe the arguments passed to the external player and the state of the preview player.
4. Repeat by double-clicking a video in the listing while its preview is still loading with autoplay enabled.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/drawer.rs:143-147`, `src/ui/preview/keyboard.rs:179-187`, `src/ui/preview/video/tests.rs:1031`), handing off a video pauses the preview player (or holds autoplay if the preview is still loading) and launches the external player via `open_location_at` with the current timestamp (`--start`, `--start-time`, or `-ss`).
- **Actual**: `MediaIntent::HandOff { at }` discards `at`, `open_with.rs:119` passes `None`, and listing activation never pauses or holds autoplay on the preview player.

## Root Cause

- `crates/strata-app/src/preview/media/mod.rs:589` ignores `at` in `MediaIntent::HandOff { .. }` and calls `super::open_current(app)`.
- `crates/strata-app/src/preview/mod.rs:573-582` (`open_current`) calls `app.browser.open_location(location)` instead of extracting the active video's handoff position, pausing playback, and invoking `open_with::open_location_at`.
- `crates/strata-app/src/open_with.rs:119` passes `None` instead of querying a `preview::prepare_handoff(app, &location)` helper that pauses an open video for that location (or marks autoplay held while loading) and returns `Option<Duration>`.
- `crates/strata-app/src/open_with/launch.rs:52-53,368-375` already implements `open_location_at` and player start-flag formatting.

## Proposed Fix

1. Add `preview::prepare_handoff(app: &mut App, location: &Location) -> Option<Duration>` that, when `location` matches the current video preview (or an in-flight video load), pauses playback / sets an autoplay-hold flag and returns the computed `hand_off_at(position, duration)`.
2. In `crates/strata-app/src/preview/media/mod.rs:589`, pass `at` from `MediaIntent::HandOff { at }` directly through to `open_with::open_location_at` (after pausing and checking `!is_chooser_mode()`).
3. In `crates/strata-app/src/preview/mod.rs:573-582` (`open_current`) and `crates/strata-app/src/open_with.rs:119`, call `preview::prepare_handoff(app, &location)` and forward the resulting `Option<Duration>` to `launch::open_location_at`.
4. Add unit tests verifying `mpv`/`vlc` command arguments receive `--start`/`--start-time` on mid-playback handoff and that autoplay stays held when a video is opened mid-load.

## Resolution

- Added `preview::prepare_handoff(app, location, tx)` backed by `Preview::handed_off` and `media::prepare_handoff`, pausing any matching media preview (video or audio, including deferred autoplay on unsuspend), recording the location to hold autoplay for in-flight or debounced loads, and computing `hand_off_at(position, duration)` for video previews with decoded video streams.
- Cleared the autoplay hold when switching to a different file in `session::show` or when the user manually starts playback (`MediaIntent::Play`).
- Wired `MediaIntent::HandOff { at }` in `preview::media` to guard chooser mode, pause and record handoff state, and forward the playback position directly to `open_with::open_location_at`.
- Wired `OpenWith`'s `BrowserEvent::OpenRequested` listener (covering listing activation and preview header `DrawerIntent::Open` via `open_current`, now settled synchronously on header click) to query `preview::prepare_handoff` and pass the resulting position to `launch::open_location_at`.
- Added behavioral tests in `crates/strata-app/src/preview/tests/media_handoff.rs` and extended `crates/strata-app/src/open_with/tests.rs` covering `mpv`/`vlc`/`celluloid`/`mplayer` start flags, mid-load and debounced autoplay holds, audio handoff pause without timestamp, and chooser-mode blocking.

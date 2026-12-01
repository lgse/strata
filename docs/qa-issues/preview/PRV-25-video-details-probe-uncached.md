---
id: PRV-25
title: "Video details probe is uncached (missing 12-file LRU)"
status: fixed
severity: P3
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

# PRV-25: Video details probe is uncached (missing 12-file LRU)

## Summary

Stepping back and forth between video previews re-spawns the sandboxed `ffprobe` metadata probe and re-scans the directory for subtitle sidecars on every visit instead of serving cached `VideoDetails` from a 12-entry LRU cache keyed by `(path, mtime, size)`, as both `main` and `strata-next`'s own `audio_details.rs` do.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-app/src/preview/media/details.rs:1-119`: `load()` unconditionally waits `LOAD_SETTLE` (50 ms) and spawns `sandbox::parse(path, ParseOperation::MediaMetadata, ...)` + `sidecar_captions(...)` with zero caching.

## Reproduction Steps

1. Open a folder containing two or more video files (`a.mp4`, `b.mp4`).
2. Preview `a.mp4` and wait for resolution/FPS/codec badges to load.
3. Step to `b.mp4` and immediately step back to `a.mp4`.
4. Observe the badges reset to loading and a fresh sandboxed `ffprobe` process is spawned for `a.mp4`.

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/video/details.rs:14,26`, `DETAILS_CACHE = 12`) and `strata-next`'s `audio_details.rs`, video metadata probes are cached in a 12-entry LRU keyed by file identity `(path, mtime, size)` (and cleared by `clear_idle_caches`), so stepping back to a recently visited unchanged video displays its badges/chapters immediately without re-running `ffprobe`.
- **Actual**: Every navigation to a video re-runs `ffprobe` and re-scans for `.srt`/`.vtt`/`.ass`/`.ssa`/`.sub` sidecars.

## Root Cause

- `crates/strata-app/src/preview/media/details.rs:29-74` has no LRU cache (unlike `crates/strata-app/src/preview/media/audio_details.rs` and `main`'s `src/ui/preview/video/details.rs:14,26`).

## Proposed Fix

1. Add a 12-entry LRU cache (`DETAILS_CACHE = 12`) keyed by `(PathBuf, mtime, size)` to `crates/strata-app/src/preview/media/details.rs` (including chapters once `PRV-07` lands), returning cached details immediately on hit and populating on miss.
2. Clear the cache inside `media::clear_idle_caches()` so idle cache eviction stays consistent.
3. Add a unit test stepping `A → B → A` and asserting `probe` runs only once per unchanged file and invalidates when `mtime` or `size` changes.

## Resolution

Added a 12-entry `Lru<TrackKey, CachedDetails>` cache (`DETAILS_CACHE = 12`) to `crates/strata-app/src/preview/media/details.rs` caching both `VideoDetails` (including `sidecar_captions`) and sorted `Vec<Chapter>` keyed by `(path, size, mtime)`. Both `MediaViewer::ready()` and `promote_to_video()` now serve cached video details immediately on hit without waiting for `LOAD_SETTLE` or spawning `ffprobe`, populate the cache only on clean uncancelled probe completion, and clear the cache in `media::clear_idle_caches()`. Added regression tests in `crates/strata-app/src/preview/media/details/tests.rs` covering `A -> B -> A` caching, `mtime`/`size` invalidation, 12-entry LRU promotion/eviction, failed/fenced/cancelled non-caching, and `clear_idle_caches()`.

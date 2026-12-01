---
id: PRV-32
title: "Raw H.264/HEVC start-rule detection checks extension/MIME only, not magic bytes"
status: fixed
severity: P3
area: preview
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [preview/preview-panel/media]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-32: Raw H.264/HEVC start-rule detection checks extension/MIME only, not magic bytes

## Summary

This existing `main` bug (known gap `#184` in `features/preview/preview-panel/media/index.md`) is still present in `strata-next`: raw Annex-B H.264/HEVC elementary streams (which lack a container index and must start at 0% instead of the user's configured `preview_video_start` percentage) are detected solely via extension/MIME string matching (`is_raw_video_stream(content_type)`), so a renamed or extensionless raw stream fails to trigger the start-from-0 rule.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-app/src/preview/media/mod.rs:112-131`: line `117` computes `let from_start = animation || is_raw_video_stream(content_type);`, checking only the guessed `content_type` string rather than container/seekability metadata from the sandboxed probe or header.

## Reproduction Steps

1. Configure `preview_video_start` to a non-zero percentage (for example, `25%`).
2. Take a raw Annex-B H.264 or HEVC elementary stream (`.h264` / `.265`) and rename it with a generic or missing extension (or a container MIME mismatch).
3. Preview the file and observe that `Opening::of` passes `start_percent = 25` instead of `0`.

## Expected vs Actual

- **Expected**: Raw elementary video streams (and any non-seekable streams regardless of filename extension) are recognized from their container/seekability properties (or Annex-B NAL start-code magic bytes) and always start at 0%.
- **Actual**: Detection relies solely on `is_raw_video_stream(content_type)`, so renamed or extensionless raw H.264/HEVC streams receive a non-zero `start_percent`.

## Root Cause

- `crates/strata-app/src/preview/media/mod.rs:117` checks `is_raw_video_stream(content_type)` before the sandboxed media decoder inspects the file's actual container format or seekability.
- Reference `main`: `src/ui/preview/media_render.rs` (known gap `lgse/strata#184`).

## Proposed Fix

1. Propagate a `seekable: bool` (or container/raw-stream flag) from the sandboxed FFmpeg decoder's `Event::Prepared(Header)` (or perform a lightweight magic-byte sniff for Annex-B start codes `00 00 01` / `00 00 00 01`).
2. In `MediaStream::prepared` (`crates/strata-app/src/preview/media/stream.rs:655-675`), skip the `start_percent` seek whenever the prepared header reports a non-seekable or raw elementary stream.
3. Add a unit test using an extensionless / renamed raw H.264 stream verifying it starts at 0% even when `preview_video_start > 0`.

## Resolution

- Added `raw_video_stream_sample` in `crates/strata-preview/src/services/preview.rs` to sniff Annex-B H.264 and HEVC NAL unit headers (`00 00 01` / `00 00 00 01` with valid parameter sets) in `reconcile_with_sample`, so extensionless and renamed/mismatched-MIME raw elementary streams classify as `video/h264` / `video/h265` without false positives on container formats.
- Propagated `raw_video: bool` in the `STRRAW01` wire `Header` flags (`crates/strata-preview/src/media.rs`, `crates/strata-preview/src/sandbox_helper/media.rs`) from the sandboxed `ffprobe` demuxer check and updated `Stream::prepared` (`crates/strata-app/src/preview/media/stream.rs`) to skip `preview_video_start` and clear `start_requested` whenever `header.raw_video` is set.
- Added unit tests covering Annex-B magic-byte sniffing, container negative cases, wire header validation, `ffprobe` renamed/disguised streams, and `Stream::prepared` start-at-0 behavior.

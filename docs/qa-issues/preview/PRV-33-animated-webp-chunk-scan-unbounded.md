---
id: PRV-33
title: "Animated WebP chunk-header scan in pure-Rust helper still has no total-chunk count cap"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Main Bug (Mutated)"
feature_nodes: [preview/preview-panel/media, preview/preview-panel/sandbox]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-33: Animated WebP chunk-header scan in pure-Rust helper still has no total-chunk count cap

## Summary

`strata-next` replaced `main`'s `services/webp_animation.rs` and FFmpeg `webp_anim` probe with a pure-Rust sandboxed `image-webp` decoder (`crates/strata-preview/src/sandbox_helper/media/webp.rs`), fixing FFmpeg 9 compatibility and remote animated WebP support. However, `main`'s unbounded RIFF chunk-scan gap (known gap `#187`) mutated into the new pure-Rust helper: `scan_cycle_duration_us` still iterates RIFF chunks until EOF with no upper cap on total non-`ANMF` chunks, allowing a crafted file packed with tiny unknown chunks to spin the header scan until the sandbox timeout.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-preview/src/sandbox_helper/media/webp.rs:153-183` (`scan_cycle_duration_us`): the `while position < end` loop tracks `frames` (for `ANMF` chunks only) and advances `position` by `8 + padded`, with zero limit on total chunk iterations.

## Reproduction Steps

1. Craft a RIFF `WEBP` file whose header declares a large `riff_size` followed by hundreds of thousands of 8-byte zero-payload unknown chunks (e.g., `JUNK\x00\x00\x00\x00`).
2. Pass the file to `scan_cycle_duration_us` (or preview it as an animated WebP).
3. Observe `scan_cycle_duration_us` loops over every single chunk sequentially with no cap on total inspected chunks.

## Expected vs Actual

- **Expected**: `scan_cycle_duration_us` enforces a hard maximum on total RIFF chunks inspected (e.g., `MAX_CHUNKS = 65_536`) and returns an `io::Error` immediately if exceeded, preventing CPU/timeout amplification from adversarial RIFF files.
- **Actual**: Only `ANMF` frame count is bounded; non-`ANMF` chunks are skipped indefinitely until EOF or sandbox timeout.

## Root Cause

- `crates/strata-preview/src/sandbox_helper/media/webp.rs:165-178`: `while position < end` increments no total-chunk counter and checks no chunk-count limit before calling `read_chunk_header` / `skip_bytes`.
- Reference `main`: `crates/strata-preview/src/services/webp_animation.rs:38-72` (known gap `lgse/strata#187`, replaced by `sandbox_helper/media/webp.rs` in `strata-next`).

## Proposed Fix

1. Define `const MAX_RIFF_CHUNKS: u32 = 65_536;` in `crates/strata-preview/src/sandbox_helper/media/webp.rs`.
2. Increment a `chunks: u32` counter on every iteration of `while position < end` in `scan_cycle_duration_us` (lines `165-178`), returning `Err(media::invalid("WebP exceeds maximum RIFF chunk count"))` if `chunks >= MAX_RIFF_CHUNKS`.
3. Add a unit test in `crates/strata-preview/src/sandbox_helper/media/webp.rs` feeding a synthetic RIFF `WEBP` buffer containing `MAX_RIFF_CHUNKS + 1` zero-length `JUNK` chunks and asserting fast rejection.

## Resolution

- Added `MAX_RIFF_CHUNKS = MAX_ANIMATION_FRAMES + 1_024` (101,024) in `crates/strata-preview/src/sandbox_helper/media/webp.rs`, keeping the existing `MAX_ANIMATION_FRAMES` (100,000) frame limit reachable while capping total RIFF chunks across all fourcc types.
- Extracted `scan_cycle_duration_us_from` and tracked total inspected chunks on every iteration of the RIFF loop, immediately returning `InvalidData` (`"WebP exceeds maximum RIFF chunk count"`) once `chunks > MAX_RIFF_CHUNKS`, and short-circuited `skip_bytes` on zero-length payloads.
- Added behavioral unit tests in `crates/strata-preview/src/sandbox_helper/media/tests/webp.rs` covering immediate rejection past `MAX_RIFF_CHUNKS` (both directly and end-to-end via `stream`), exact-boundary acceptance at `MAX_RIFF_CHUNKS`, and valid animated WebPs with auxiliary non-`ANMF` chunks.

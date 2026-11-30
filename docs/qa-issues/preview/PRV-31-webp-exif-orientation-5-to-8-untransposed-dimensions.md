---
id: PRV-31
title: "WebP EXIF orientation 5-8 reports stored dimensions while displaying rotated"
status: fixed
severity: P2
area: preview
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [preview/preview-panel/sandbox]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-31: WebP EXIF orientation 5-8 reports stored dimensions while displaying rotated

## Summary

This existing `main` bug (known gap `#191` in `features/preview/preview-panel/sandbox.md`) is still present in shared `strata-preview` code on `strata-next`: when rendering a WebP image carrying EXIF orientation 5–8 (90°/270° rotated/transposed), `render_webp` rotates the pixels for display, but `read_webp_dimensions` returns the raw untransposed stored canvas dimensions from `WebPDecoder::dimensions()`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-preview/src/sandbox_helper/raster.rs:123-130,175-186`:
  - `read_webp_dimensions` (lines `128-130`) calls `decoder_dimensions(&WebPDecoder::new(reader).ok()?)`, which reads raw `decoder.dimensions()` without inspecting `decoder.orientation()`.
  - By contrast, `render_webp` (lines `184-186`) reads `let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);` and calls `image.apply_orientation(orientation);`.

## Reproduction Steps

1. Create a rectangular WebP image (for example, `600×400` stored pixels) with an EXIF `Orientation` tag of `6` (Rotate 90° CW) or `8` (Rotate 270° CW).
2. Inspect the image's reported dimensions via `strata-preview` metadata / file listing Dimensions column / preview properties.
3. Compare reported dimensions (`600 × 400`) against the displayed oriented image (`400 × 600`).

## Expected vs Actual

- **Expected**: For WebP images with EXIF orientation 5–8 (`Rotate90`, `Rotate270`, `Rotate90FlipH`, `Rotate270FlipH`), `read_webp_dimensions` swaps `(width, height)` to match the oriented display dimensions (consistent with JPEG and HEIF/ISOBMFF orientation handling).
- **Actual**: `read_webp_dimensions` returns raw stored `(width, height)`, so portrait rotated WebPs report landscape dimensions and vice versa.

## Root Cause

- `crates/strata-preview/src/sandbox_helper/raster.rs:128-130` (`read_webp_dimensions`) returns `decoder_dimensions(&decoder)` without checking `decoder.orientation()` for orientations that transpose axes (`5..=8`).
- Shared with `main` (`lgse/strata#191`).

## Proposed Fix

1. In `crates/strata-preview/src/sandbox_helper/raster.rs:128-130` (`read_webp_dimensions`), construct `let mut decoder = WebPDecoder::new(reader).ok()?;`, read `(w, h) = decoder_dimensions(&decoder)?`, inspect `decoder.orientation()`, and swap `(h, w)` when `orientation` transposes axes (`Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Rotate90FlipH | Orientation::Rotate270FlipH`).
2. Add a unit test in `crates/strata-preview/src/sandbox_helper/` constructing or decoding a WebP with EXIF orientation 6 and 8 and asserting `image_dimensions` returns swapped `(height, width)` matching the rendered orientation.

## Resolution

Updated `read_webp_dimensions` in `crates/strata-preview/src/sandbox_helper/raster.rs` to inspect `WebPDecoder::orientation()` and transpose `(width, height)` for EXIF orientations 5–8 (`Rotate90`, `Rotate270`, `Rotate90FlipH`, `Rotate270FlipH`), matching `render_webp` and animated WebP orientation handling. Added behavioral unit tests in `crates/strata-preview/src/sandbox_helper/raster/tests.rs` covering EXIF orientations 1–8 as well as missing and malformed EXIF chunks across `read_webp_dimensions`, `image_dimensions`, `render_webp`, and `browser_render`.

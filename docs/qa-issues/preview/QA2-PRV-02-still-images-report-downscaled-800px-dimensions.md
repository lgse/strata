---
id: QA2-PRV-02
title: "Still image previews report sandbox-downscaled 800 px buffer dimensions instead of actual source dimensions"
status: fixed
severity: P2
area: preview
source_pass: pass2
category: "Rune Bug"
feature_nodes: [preview/preview-panel]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-PRV-02: Still image previews report sandbox-downscaled 800 px buffer dimensions instead of actual source dimensions

## Summary

Every still image preview larger than the sandbox rasterizer's 800 px max-edge cap reports the downscaled preview buffer's dimensions (e.g., `800 × 67` or `67 × 800`) in both the bottom preview caption and the image's AccessKit description, instead of the real source file's pixel dimensions (`2400 × 200` or `200 × 2400`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` reproduction on repinned Rune `81d3d067`:
    - `wide_pano.png` (`2400×200`): `image#preview-image-picture role="image" name="wide_pano.png" description="800 × 67" text="53%"`
    - `tall_strip.png` (`200×2400`): `image#preview-image-picture role="image" name="tall_strip.png" description="67 × 800" text="73%"` (and visually `67 × 800` in `img-tall.png`).
  - Source verified at `crates/strata-app/src/preview/image.rs:27-58`: `ImageViewer::from_png` decodes the already-downscaled sandbox PNG and sets `size_px: [orig_w, orig_h]` directly from `decoded.width()` / `decoded.height()`.

## Reproduction Steps

1. Create two images exceeding 800 px on one edge:
   ```bash
   magick -size 2400x200 gradient:#e74c3c-#f1c40f wide_pano.png
   magick -size 200x2400 gradient:#27ae60-#8e44ad tall_strip.png
   ```
2. Open each image in the preview panel and run `{"query":"tree"}` (or inspect the bottom caption):
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv send '{"select":{"entry":"wide_pano.png"}}' '{"sleep":300}' '{"query":"tree"}'
   "$QA" ver-prv send '{"select":{"entry":"tall_strip.png"}}' '{"sleep":300}' '{"query":"tree"}'
   ```
3. Observe `description="800 × 67"` and `description="67 × 800"` instead of `2400 × 200` and `200 × 2400`.

## Expected vs Actual

- **Expected**: Matching `main`, the image preview caption and accessible description report the source file's actual oriented pixel dimensions (`2400 × 200`, `200 × 2400`), independent of the sandbox preview raster's 800 px downscaling limit.
- **Actual**: `ImageViewer::from_png` sets `size_px` from the downscaled PNG returned by the sandbox helper, capping the reported max dimension at `800` for every photo or large image.

## Root Cause

- `crates/strata-app/src/preview/image.rs:27-58` (`ImageViewer::from_png`) takes only `(entry, png, cache)` and computes `orig_w = decoded.width()`, `orig_h = decoded.height()`, storing `size_px: [orig_w, orig_h]`.
- Because `PreviewContent::Rasterized` was downscaled inside `strata-preview`'s sandbox helper (max edge 800 px) before returning PNG bytes, `decoded.width()/height()` reflect the thumbnail/preview raster rather than the true source image dimensions (which the sandbox helper already probes via `raster::image_dimensions` or which `entry.image_dimensions` carries).

## Proposed Fix

1. Carry the source image's true oriented pixel dimensions `source_size: Option<(u32, u32)>` on `PreviewContent::Rasterized` (populated from `raster::image_dimensions` inside `strata-preview`, taking care to account for EXIF orientation as in `PRV-31`; falling back to `entry.image_dimensions` if known, then `decoded` dimensions for SVGs/covers without intrinsic raster dimensions).
2. In `crates/strata-app/src/preview/image.rs:27-58`, display `source_size` in `size_px` (caption & accessible description) while keeping `viewport.set_content` accurate for zoom percentage calculations.
3. Add a unit/offscreen test previewing a `2400×200` PNG and asserting the caption and `image#preview-image-picture` description read `"2400 × 200"`.

## Resolution

Carried oriented source image dimensions (`source_size: Option<(u32, u32)>`) from `strata-preview` (both persistent browser worker responses and one-shot sandbox `result.meta` output for `PreviewImage` and `PreviewRaw`, preserving EXIF/ISOBMFF/RAW orientation and validating bounds) through `ParseOutput` and `PreviewContent::Rasterized` into `ImageViewer::from_png`. `ImageViewer` now prefers `source_size` (falling back to `entry.image_dimensions` and then decoded PNG dimensions for covers or rasters without intrinsic size) for the caption and `image#preview-image-picture` AccessKit description, while keeping `ViewportState::set_content` matched to the decoded preview raster so fitting, zooming, and checkerboard alignment remain distortion-free. Added behavioral unit and offscreen tests in `strata-preview` and `strata-app` covering downscaled wide/tall PNG images, EXIF-rotated WebP, SVGs, small images, and fallback paths.

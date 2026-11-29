---
id: SET-22
title: "Missing Icons-view and large-size SVG stroke-weight compensation"
status: blocked-upstream
severity: P2
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/themes/icons]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: ["anomalyco/rune#2858", "anomalyco/rune#2859"]
consolidated_ids: []
---

# SET-22: Missing Icons-view and large-size SVG stroke-weight compensation

## Summary

In `main`, vector file and folder icons optically compensate stroke weight across view modes and icon sizes: Lucide outlines draw at `0.5×` stroke weight in Icons view, icons larger than 64 logical px thin strokes by `(64 / size)^0.35` (`~0.62×` at 256 px), and 16×16 Catppuccin icons scale strokes by `4/3` in Icons view (to match 24×24 folders) and `3/4` in List rows. In `strata-next`, `entry_glyph()` renders pre-baked static SVGs via `rune::icon(art, points)` with no stroke-weight scaling, causing Lucide strokes to grow linearly to `~21.3 px` thick at 256 px tile size.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source` — **Blocked upstream on `anomalyco/rune#2858`** (note: SVG `stroke-dasharray` was already fixed in Rune `81d3d067` via `#2483`; `<clipPath>` in monochrome SVGs remains open in `anomalyco/rune#2859`)
- **Evidence**:
  - `crates/strata-components/src/thumbnails/part.rs:340-346` (`entry_glyph`) and `crates/strata-components/src/icons_grid/tile.rs:98-107` (`placeholder`) pass static `Icon` descriptors directly to `rune::icon(art, points)` with no stroke multiplier.
  - `crates/strata-kit/src/icons/lucide/generate.rs:159-190`: generates fixed `&'static str` SVG bodies at build time.
  - Verified in Rune `81d3d067` (`crates/rune-text/src/icon.rs` and `crates/rune/src/el/visuals.rs`): no `El::icon_stroke_scale` or stroke-width multiplier API exists yet (`anomalyco/rune#2858`), and monochrome rasterizer still ignores `<clipPath>` (`crates/rune-text/src/icon.rs:444`, `anomalyco/rune#2859`).

## Reproduction Steps

1. Open a directory containing folders alongside Lucide (`File icon colors = Theme`) and Catppuccin (`File icon colors = Brand`) file icons in Icons view.
2. Zoom icon size up to 128 px and 256 px (`Ctrl++`).
3. Visually compare stroke thickness against `main` at 32, 64, 128, and 256 px — Lucide strokes scale linearly (`8.33%` of icon size, reaching `~21.3 px` at 256 px) instead of thinning optically.

## Expected vs Actual

- **Expected**: Lucide outlines use `0.5×` stroke weight in Icons view, strokes above 64 logical px thin by `(64 / size)^0.35`, and Catppuccin icons equalize strokes by `4/3` in Icons view and `3/4` in List rows (`main`: `src/assets.rs`, `src/assets/vector.rs`, `lgse/strata#1416`, `lgse/strata#1588`).
- **Actual**: All icons render at fixed linear SVG `stroke-width` at every size and in every view mode.

## Root Cause

- **Upstream Rune API gap (`anomalyco/rune#2858`)**: `rune::Icon` takes `body: &'static str` and neither `El` nor Rune's monochrome/`resvg` icon rasterizers accept a per-element stroke-width multiplier (quantized in the glyph atlas / `color_icon` cache key).
- **Related low-priority Rune gap (`anomalyco/rune#2859`)**: Rune's monochrome SVG rasterizer skips `<defs>`/`<clipPath>` (`crates/rune-text/src/icon.rs:444`).
- **Strata call sites**: `crates/strata-components/src/thumbnails/part.rs:340-346`, `crates/strata-components/src/icons_grid/tile.rs:98-107`, `crates/strata-kit/src/icons/lucide/generate.rs:159-190`.
- `main` reference: `src/assets.rs`, `src/assets/vector.rs`.

## Proposed Fix

1. Once `anomalyco/rune#2858` ships a per-element stroke-scale multiplier (e.g., `El::icon_stroke_scale(scale: f32)` across monochrome and multi-color `resvg` icons), compute the optical stroke scale factor in `strata-components` (`entry_glyph` / `icons_grid/tile.rs` / list row icons):
   - Icons view Lucide: `0.5 * large_scale(points)`
   - Icons view Catppuccin: `(4.0 / 3.0) * large_scale(points)`
   - List/Columns Catppuccin: `0.75`
   - Where `large_scale(size) = if size > 64.0 { (64.0 / size).powf(0.35) } else { 1.0 }`.
2. Verify visually via screenshot comparisons of Icons view at 32, 64, 128, and 256 px (folders beside Lucide and Catppuccin file icons) and List view.

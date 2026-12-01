---
id: QA2-PRV-08
title: "Preview accessibility and polish defects: exposed header middots, media mute/play button roles & duplicate description, tall-image checkerboard sliver, and divider hover caption overlap"
status: fixed
severity: P3
area: preview
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [preview/preview-panel, preview/preview-panel/media, preview/preview-panel/layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-PRV-08: Preview accessibility and polish defects: exposed header middots, media mute/play button roles & duplicate description, tall-image checkerboard sliver, and divider hover caption overlap

## Summary

Four related minor accessibility and visual-polish defects occur across the preview drawer:
1. Decorative `"·"` separators in `preview-details` are exposed as live screen-reader labels instead of marked `.a11y_hidden()`.
2. `button#preview-media-mute` uses `role="button"` (no toggle state) and duplicates identical `name` and `description` (`"Mute/unmute (Ctrl+Alt+M)"`), and `button#preview-media-play` uses `role="button"` while `button#preview-route-play` uses `role="toggle button"`.
3. Opaque tall images (`tall_strip.png`, `200×2400` downscaled to `67×800`) leak a ~4 px transparency checkerboard sliver below their bottom edge due to backdrop vs fitted-image subpixel sizing.
4. Hovering `splitter#preview-grip` at 300 px drawer width paints the `"Preview panel minimum width"` caption pill directly over the preview filename and header buttons (`View source`, `Find`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**: Live `qa-agent.sh ver-prv` reproductions on repinned Rune `81d3d067`:
  - Exposed middots (`rich.md` / `long_500.txt` `query: tree`):
    ```text
    label#preview-detail-0 role="label" name="27.6 kB" description="Size"
    label role="label" name="·"
    label#preview-detail-1 role="label" name="Just now" description="Modified"
    label role="label" name="·"
    label#preview-detail-2 role="label" name="text/plain" description="Type"
    ```
  - Media mute/play a11y (`clip.mp4` `query: tree`):
    ```text
    button#preview-media-mute role="button" name="Mute/unmute (Ctrl+Alt+M)" description="Mute/unmute (Ctrl+Alt+M)" (1084,492 24x24)
    button#preview-media-play role="button" name="Play or pause" description="Play/Pause (Ctrl+Alt+Space)" (964,608 24x24)
    ```
  - Source verified at:
    - `crates/strata-components/src/preview_drawer/header.rs:277` (missing `.a11y_hidden()` on `text("·")`)
    - `crates/strata-components/src/media_player/transport.rs:198-215` (sets `.label(mute_label.clone()).help(mute_label)` without toggle state)
    - `crates/strata-components/src/preview_drawer/divider.rs:165-174` (places `preview-divider-caption` unconditionally at `(x, look.space.sm)` directly over the header bar)
    - `crates/strata-components/src/viewers/viewport/mod.rs` (checkerboard backdrop vs fitted image rounding).

## Reproduction Steps

1. **Header middots**: Preview any file (`long_500.txt` or `rich.md`) and run `{"query":"tree"}`; observe `label role="label" name="·"` entries inside `group#preview-details`.
2. **Media mute/play**: Preview `clip.mp4` and run `{"query":"tree"}`; observe `button#preview-media-mute` has `role="button"` and identical `name == description`.
3. **Checkerboard sliver**: Preview `tall_strip.png` (`200×2400`) in a `1200×760` window and inspect the bottom edge of the rendered image.
4. **Divider hover caption**: Shrink preview drawer to 300 px width, hover over `splitter#preview-grip` (`x = 900`), and observe `"Preview panel minimum width"` painted directly over the header title and buttons.

## Expected vs Actual

- **Expected**:
  1. Decorative `"·"` separators are `.a11y_hidden()`.
  2. `preview-media-mute` exposes toggle/pressed semantics (or distinct accessible name `"Mute"` + shortcut tooltip without duplicating `name == description`), and media/route play buttons use consistent accessible roles.
  3. Opaque images do not show transparency checkerboard peeking past their rendered edges.
  4. The divider hover caption avoids covering the preview header title and interactive buttons (e.g., positioned over the divider edge or below the header bar).
- **Actual**: All four polish and accessibility issues occur on `strata-next` @ `8c235cb5c` + Rune `81d3d067`.

## Root Cause

- `crates/strata-components/src/preview_drawer/header.rs:277`: `text("·").font(k.ty.small).color(k.c.text_muted)` lacks `.a11y_hidden()`.
- `crates/strata-components/src/media_player/transport.rs:198-215`: passes the same `mute_label` string to both `.label(...)` and `.help(...)` (which populates AccessKit `description`) and builds a plain `IconButton` rather than a toggle button with `pressed(st.muted())`.
- `crates/strata-components/src/preview_drawer/divider.rs:165-174`: pins `preview-divider-caption` at `(x, look.space.sm)` (`y = 8`), directly colliding with `preview-header`'s `y = 0..36` band inside the drawer.
- `crates/strata-components/src/viewers/viewport/mod.rs`: transparency checkerboard backdrop sizing/rounding can exceed the drawn image rect by a few subpixels on high-aspect-ratio images (and is drawn even for opaque images without alpha).

## Proposed Fix

1. Add `.a11y_hidden()` to `text("·")` in `crates/strata-components/src/preview_drawer/header.rs:277`.
2. In `crates/strata-components/src/media_player/transport.rs:198-215`, give `preview-media-mute` toggle-button semantics (`pressed(st.muted())`) with a concise accessible `.label(tr("Mute"))` and shortcut `.help(mute_label)` (never duplicating `name == description`), and align `preview-media-play` and `preview-route-play` roles consistently.
3. In `crates/strata-components/src/preview_drawer/divider.rs:165-174`, offset `preview-divider-caption` below the header bar (or align it over the grip without covering header buttons).
4. In `crates/strata-components/src/viewers/viewport/mod.rs`, floor/match the checkerboard backdrop bounds strictly inside the drawn image rect (and skip checkerboard for opaque images).
5. Add a11y tree assertions verifying no `"·"` labels appear in `preview-details`, `preview-media-mute` has `name != description` and toggle state, and `preview-divider-caption` does not overlap header controls.

## Resolution

Fixed all four preview accessibility and polish defects:
1. Marked decorative `"·"` separators in `crates/strata-components/src/preview_drawer/header.rs` with `.a11y_hidden()`.
2. Split `media_player::Labels` into distinct `mute` (`"Mute / unmute"`) and `mute_tooltip` (`"Mute/unmute ({keys})"`), gave both `preview-media-mute` and `preview-media-play` toggle-button semantics (`.checked(st.muted())` / `.checked(st.playing())`) matching `preview-route-play`, and ensured icon buttons never duplicate identical `name == description` (including `Plain`/`Animation` media and unbound shortcuts). Updated `tests/qa/scenarios/preview_video/video-preview-badges-next-video.jsonl` for the toggle-button role on `Play or pause`.
3. Tracked alpha presence in `ImageViewer::from_png` so opaque images skip the transparency checkerboard, switched `Viewport` to fill its aspect-sized box directly when texture and content aspect ratios match (preventing subpixel-rounding × aspect-ratio `SurfaceFit::Fit` shrinkage on tall/wide transparent images), clipped `checkerboard` to its snapped bounds, and constrained fallback mismatched-aspect checkerboards to the fitted rect.
4. Positioned `preview-divider-caption` (and the drag outline caption) below the preview header/find top clearance (`BODY_KEY` top offset, floored at the header bar minimum) with width clamped to the remaining split width so it never overlaps header controls at narrow 300 px widths or large text sizes.

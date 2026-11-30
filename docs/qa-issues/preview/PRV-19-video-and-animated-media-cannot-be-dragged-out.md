---
id: PRV-19
title: "Video and animated-media previews cannot be dragged out as files"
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

# PRV-19: Video and animated-media previews cannot be dragged out as files

## Summary

Unlike `ImageView`, `ModelView`, `RouteView`, and the preview header handle (which all support dragging the previewed file out to another folder or external application), `MediaPlayer` does not expose or attach a `.drag_source(...)` hook. Users cannot drag a video or animated GIF/WebP from the preview media surface.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-components/src/media_player/mod.rs:99-163` (`MediaPlayer` struct has no `drag` field or `.drag_source(...)` builder method) and `crates/strata-app/src/preview/media/mod.rs:706-714` (`build_view` attaches no `crate::dnd::binder(app)` / `crate::dnd::preview_drag_source()`).

## Reproduction Steps

1. Preview a video (`clip.mp4`) or animated image (`anim.gif` / animated `.webp`).
2. Press and drag from the video/animation frame surface toward a sidebar folder, another column, or an external application window.
3. Compare with dragging from a still PNG image preview (`ImageView`).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/preview/media_render.rs`, `features/preview/preview-panel/media/index.md`) and `ImageView`/`ModelView`/`RouteView` in `strata-next`, dragging the video or animated-media frame surface initiates an outbound file drag for the previewed file (while preserving clicks/double-clicks and keeping seek/volume controls unaffected).
- **Actual**: Dragging the video or animated-media frame does nothing; only dragging the preview header handle starts a file drag.

## Root Cause

- `crates/strata-components/src/media_player/mod.rs:99-163` omits the optional `drag: Option<(Dnd<S>, DragSource<S>)>` builder method that `Viewport`, `ImageView`, `ModelView`, and `RouteView` support.
- `crates/strata-app/src/preview/media/mod.rs:706-714` therefore never wires `crate::dnd::binder(app)` and `crate::dnd::preview_drag_source()` onto `MediaPlayer`.
- Reference `main`: `src/ui/preview/media_render.rs`.

## Proposed Fix

1. Add `.drag_source(dnd: Dnd<S>, source: DragSource<S>)` to `MediaPlayer` (`crates/strata-components/src/media_player/mod.rs`) and attach it exclusively to the video/animation viewport surface in `media_player/video.rs` (not the seek bar or volume slider, and keeping double-click handoff / click play-pause working cleanly).
2. Wire `.drag_source(crate::dnd::binder(app), crate::dnd::preview_drag_source())` in `crates/strata-app/src/preview/media/mod.rs:706-714`, matching `ImageView` (`preview/image.rs`).
3. Add a component/integration test verifying a drag initiated on `preview-media-frame` starts a file drag payload without breaking click/double-click or timeline scrubbing.

## Resolution

- Added `.drag_source(dnd: Dnd<S>, source: DragSource<S>)` to `MediaPlayer` (`crates/strata-components/src/media_player/mod.rs`) and attached it exclusively to the video/animation frame surface (`{key}-frame`) in `crates/strata-components/src/media_player/video.rs`, leaving the timeline, volume slider, transport controls, and audio view untouched while preserving click play/pause and keyboard handoff.
- Wired `.drag_source(crate::dnd::binder(app), crate::dnd::preview_drag_source())` in `crates/strata-app/src/preview/media/mod.rs::build_view`, recognized `preview-media-frame` in `InWindowDrag::started_in_preview` (`crates/strata-app/src/dnd/drag.rs`), and stored `OffscreenSource`'s press origin on `router::Core` (`crates/strata-app/src/dnd/router.rs`) so view rebuilds during a held press do not discard it.
- Added behavioral tests in `crates/strata-components/src/media_player/tests.rs` and `crates/strata-app/src/preview/tests/media_drag.rs`.

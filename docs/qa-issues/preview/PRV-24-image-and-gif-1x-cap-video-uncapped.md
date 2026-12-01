---
id: PRV-24
title: "Still images and animated GIFs/WebPs cap at 1x native size instead of 2x (and video has no 2x cap)"
status: fixed
severity: P3
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# PRV-24: Still images and animated GIFs/WebPs cap at 1x native size instead of 2x (and video has no 2x cap)

## Summary

`main` specifies that still images, animated GIFs/WebPs, and videos enlarge up to at most 2× their native pixel dimensions when displayed in a large preview drawer (while G-code thumbnails stay capped at 1×). On `strata-next`, still images and animated GIFs/WebPs use `Mode::ScaleDown` (`.min(1.0)`, capping at 1×), while videos use `Mode::Fit` (no 2× upper cap, enlarging low-resolution videos arbitrarily).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-prv` repro on Rune `81d3d067`: opening `small_200.png` (`200×200`) inside a `425×582` viewport (`query: tree`) reports `image#preview-image-picture name="small_200.png" description="200 × 200" text="100%"` (capped at 1× instead of enlarging to `200%` / `400×400`).
  - Source verified at:
    - `crates/strata-app/src/preview/image.rs:49`: `ViewportState::new(Mode::ScaleDown)`.
    - `crates/strata-components/src/media_player/state.rs:169`: uses `Mode::ScaleDown` for animations and `Mode::Fit` for video.
    - `crates/strata-components/src/viewers/viewport/zoom.rs:114-120`: `Mode::Fit => ratio(f32::min)` (no cap) and `Mode::ScaleDown => ratio(f32::min).min(1.0)` (1× cap).

## Reproduction Steps

1. Create a `200×200` PNG (`small_200.png`), a `200×200` animated GIF, and a `200×200` MP4 video.
2. Open each in a preview drawer with viewport >= `500×500` px:
   ```bash
   export STRATA_QA_REPO=/home/wmfeht/dev/strata-next
   "$QA" ver-prv start --pref single_click_previews=true --pref browser_mode=list
   "$QA" ver-prv send '{"select":{"entry":"small_200.png"}}' '{"sleep":300}' '{"query":"tree"}'
   ```
3. Observe `small_200.png` renders at `100%` (`200×200`) instead of `200%` (`400×400`), while a `200×200` MP4 in a `1000 px` drawer enlarges beyond `400×400` (`>200%`).

## Expected vs Actual

- **Expected**: Matching `main` (`features/preview/preview-panel/layout.md` Behavior #33), still images, animated GIFs/WebPs, and videos fit the viewport up to a maximum enlargement of 2× native size (`min(fit, 2.0)`), while G-code thumbnails remain capped at 1× (`Mode::ScaleDown`).
- **Actual**: Still images and animated GIFs/WebPs cap at 1× (`Mode::ScaleDown`), while videos use uncapped `Mode::Fit`.

## Root Cause

- `crates/strata-components/src/viewers/viewport/zoom.rs:106-121` only provides `Mode::Fit` (unbounded) and `Mode::ScaleDown` (hardcoded `.min(1.0)`), with no `max_scale` / 2× cap mode.
- `crates/strata-app/src/preview/image.rs:49` uses `Mode::ScaleDown` for all `ImageViewer`s (including still images and G-code thumbnails alike), and `crates/strata-components/src/media_player/state.rs:169` selects `Mode::Fit` for video and `Mode::ScaleDown` for animations.

## Proposed Fix

1. Add a bounded-fit variant (e.g., `Mode::FitMax(f32)` or `Mode::ScaleUpTo(f32)`) in `crates/strata-components/src/viewers/viewport/zoom.rs` computing `ratio(f32::min).min(max_scale)`.
2. Use `2.0` max scale for regular still images (`preview/image.rs`, keeping `1.0` for G-code thumbnails), animated GIFs/WebPs, and videos (`media_player/state.rs`).
3. Add unit tests in `viewers/viewport` and `preview` verifying a `200×200` PNG, GIF, and video each fit at `400×400` in a `1000×1000` viewport while a `200×200` G-code thumbnail stays `200×200`.

## Resolution

Added `Mode::FitMax(f32)` to `strata_components::viewers::viewport::Mode` (with pre-layout stand-in sizing and invalid-cap normalization to `Mode::Fit` in `new`, `set_default_mode`, and `set_mode`) and `layout::MAX_UPSCALE` (`2.0`) matching `main`. Updated still-image previews (`crates/strata-app/src/preview/image.rs`, keeping `Mode::ScaleDown` for G-code thumbnails) and video/animation/plain media previews (`crates/strata-components/src/media_player/state.rs` and `video.rs`) to use `Mode::FitMax(MAX_UPSCALE)`, capping `media-frame-wrap`/`media-frame` (and thus ambient glow, rounded clipping, poster/seek covers, and hover bubble) to the 2× fit cap while measuring the uncapped available slot for `MediaState::decode_size`/`check_decode`. Embedded G-code model thumbnails remain on `Mode::ScaleDown`. Added behavioral unit tests in `viewers::viewport`, `viewers::model`, `media_player`, and `preview::image`.

---
id: PRV-27
title: "3D model view renders show default cursor instead of wait cursor"
status: blocked-upstream
severity: P3
area: preview
source_pass: pass1
category: "Parity Gap"
feature_nodes: [preview/preview-panel/model-views]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: ["anomalyco/rune#2853"]
consolidated_ids: []
---

# PRV-27: 3D model view renders show default cursor instead of wait cursor

## Summary

While a 3D model preview preset or camera orbit is actively rendering, `main` displays a busy `wait` cursor over the model viewport. On `strata-next`, `ModelView` falls back to `Cursor::Default` because Rune (`81d3d067`) still lacks a `Cursor::Wait` variant (tracked upstream in `anomalyco/rune#2853`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified directly in `crates/strata-components/src/viewers/model/mod.rs:105-113`:
  ```rust
  // Rune has no wait cursor (draft R-C14b-2, module docs): the default stands in for it.
  let picture = col()
      .w_full()
      .h_full()
      .cursor(if rendering {
          Cursor::Default
      } else {
          Cursor::Grab
      })
  ```
  Upstream Rune `81d3d067` exposes `Cursor::Progress` (arrow + spinner) but still lacks `Cursor::Wait` (`wait`), filed as `anomalyco/rune#2853`.

## Reproduction Steps

1. Open a large `.stl`, `.obj`, `.3mf`, or `.glb` 3D model in the preview panel.
2. Click one of the camera view preset buttons (or drag-orbit the model) and hover the pointer over the model viewport while it is dimmed and re-rendering.
3. Observe the pointer cursor shape.

## Expected vs Actual

- **Expected**: Matching `main` (`features/preview/preview-panel/model-views.md`), the pointer switches to the system `wait` cursor while the model view is rendering, then returns to `grab` once ready.
- **Actual**: The pointer reverts to `Cursor::Default` during rendering.

## Root Cause

- Upstream Rune `crates/rune/src/input/cursor.rs` omits `Cursor::Wait` (`anomalyco/rune#2853`), though `Cursor::Progress` already exists.
- `crates/strata-components/src/viewers/model/mod.rs:105-113` therefore uses `Cursor::Default` when `rendering` is `true`.

## Proposed Fix

1. Once `anomalyco/rune#2853` adds `rune::Cursor::Wait`, update `crates/strata-components/src/viewers/model/mod.rs:109-111` to use `Cursor::Wait` when `rendering` is `true` (optionally using `Cursor::Progress` as an interim visual busy cue before `#2853` lands, since `Cursor::Progress` is already available in Rune `81d3d067`).
2. Add a component test verifying `rt.cursor()` returns `Cursor::Wait` while `st.rendering()` is `true` and `Cursor::Grab` once rendering completes.

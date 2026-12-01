---
id: BRW-SEL-20
title: "Dragging from blank sidebar or pane-header space in a single-selection file chooser starts a multi-selection marquee"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/selection/marquee, integration/portal-file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-20: Dragging from blank sidebar or pane-header space in a single-selection file chooser starts a multi-selection marquee

## Summary

In a single-selection or Save portal file chooser, rubber-band marquee selection must be disabled. While `Collection::origin_drag` (used by the preview drawer) checks `PointerSettings::multiple` and refuses to start a marquee, `pointer/marquee.rs::leading_origin_drag` (attached to blank sidebar space and blank pane-header space) never checks `app.chooser.allows_multiple()`, allowing users to start a marquee from the sidebar or pane header and select multiple files in a single-selection chooser.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/pointer/marquee.rs:215-232, 295-334` (`begin_origin_band`, `leading_origin_drag`): never checks `app.chooser.allows_multiple()` or `PointerSettings::multiple` before calling `m.begin(pts.anchor, mods, cx)` and `m.moved(...)`.
  - Contrast with `crates/strata-components/src/collection/element/origin.rs:95-100`, which explicitly guards `if pointer.is_some_and(|p| !p.multiple) { ... return; }`.

## Reproduction Steps

1. Open Strata as a single-selection Open File or Save File portal chooser (`multiple = false`) on a directory containing several files.
2. Press the primary mouse button on blank sidebar space (below the `DEVICES` list) or blank pane-header space and drag across multiple entries in the file list.
3. Observe a marquee selection band draws and selects multiple entries simultaneously despite single-selection mode.

## Expected vs Actual

- **Expected**: Matching `main` (`features/browser/selection/marquee.md`), no marquee band starts in a single-selection or Save file chooser regardless of whether the drag begins in the listing, preview drawer, sidebar, or pane header.
- **Actual**: Dragging from blank sidebar or pane-header space bypasses the single-selection guard and draws a multi-selection marquee.

## Root Cause

- `crates/strata-app/src/pointer/marquee.rs:215-232, 295-334`: `leading_origin_drag` / `begin_origin_band` invokes `MarqueeController::begin` directly on the target collection without checking `app.chooser.allows_multiple()` (unlike `crates/strata-components/src/collection/element/origin.rs:95-100`).
- Reference in `main`: `src/ui/marquee/origin.rs`, `src/ui/marquee/state.rs`.

## Proposed Fix

1. In `crates/strata-app/src/pointer/marquee.rs`, check `if !app.chooser.allows_multiple()` before starting the origin band in `move_origin` / `begin_origin_band` (preserving plain-press selection clear on `Phase::Down` if intended, or returning early before storing `OriginPress`).
2. Add a hosted test in `crates/strata-app/src/pointer/tests.rs` dragging from blank sidebar and pane-header space inside a single-selection chooser and asserting no marquee starts and selection stays single-item.

## Resolution

Guarded `leading_origin_drag` and `begin_origin_band` in `crates/strata-app/src/pointer/marquee.rs` on `app.chooser.allows_multiple()` so single-selection Open and Save choosers still clear selection on plain press in blank sidebar/pane-header space (matching `Collection::origin_drag` and `main`) without arming `OriginPress` or starting a marquee band on drag. Added hosted regression tests in `crates/strata-app/src/pointer/tests.rs` covering single-selection Open, Save, and multi-selection Open choosers across List, Icons, and Columns views.

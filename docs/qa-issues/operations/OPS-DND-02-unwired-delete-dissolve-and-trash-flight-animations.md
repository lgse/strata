---
id: OPS-DND-02
title: "Permanent-delete dissolve and Trash flight animations are unwired in strata-app"
status: fixed
severity: P1
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/delete/dissolve, operations/trash/animation]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-02: Permanent-delete dissolve and Trash flight animations are unwired in strata-app

## Summary

Although `crates/strata-components/src/motion/` already implements `MotionLayer`, `Effects`, `Dissolve`, `Flight` (inbound, outbound, and release), and Trash button pulses (impact, release, shake), `strata-app` never imports, mounts, or triggers any of them. Permanent deletions play no 560 ms fragment dissolve, Move to Trash flies no file icons to the sidebar Trash button, and Trash restores play no outbound flight or release burst.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `rg "MotionLayer|Dissolve|Flight" crates/strata-app/src/` returns zero motion-layer hits (only `InFlightGuard` in `settings_dialog/updates/coordinator.rs`).
  - `crates/strata-app/src/trash.rs:324-329` (`move_to_trash`) and `trash.rs:516-520` (`delete_confirmed`) call `app.browser.delete(...)` / `app.browser.delete_permanently(...)` directly with no animation preparation or row-freeze capture.
  - `crates/strata-components/src/motion/mod.rs` is currently only exercised by `crates/strata-gallery/src/scenes/c23.rs`.

## Reproduction Steps

1. Launch `strata` with animations enabled (`animations: true` in settings / `look.animations == true`).
2. Select a file and press `Delete` (Move to Trash): observe the row simply vanishes with no flying icon to the sidebar Trash button and no Trash icon impact pulse.
3. Select a file, press `Shift+Delete`, and confirm permanent deletion: observe the row vanishes immediately with no 560 ms fragment dissolve and no surviving-row freeze during playback.
4. Press `Ctrl+Z` to undo Move to Trash: observe no outbound flight from the Trash icon back to the restored row (and no upward release burst while viewing Trash).

## Expected vs Actual

- **Expected**: On `main` (`src/ui/browser/dissolve_delete.rs`, `src/ui/browser/fly_to_trash.rs`, `src/ui/browser/trash.rs:181-226,293-304`, `src/ui/browser/trash/delete_dialog.rs:304-306,351-361`, `src/ui/browser/trash/restore.rs:228-249`, `src/ui/browser/progress/context.rs:214-260`), quick permanent deletes play the 560 ms dissolve while holding surviving rows and deferring `"This directory is empty"`, quick Move to Trash flies icons to the sidebar Trash icon with impact pulse, restores play outbound/release flight, and pending animations cancel cleanly if a progress dock card presents after 350 ms (or for ≥16 items) or when reduced motion is active.
- **Actual**: None of `strata_components::motion` is mounted or triggered anywhere in `strata-app`.

## Root Cause

- `crates/strata-app/src/shell/` never mounts `strata_components::motion::MotionLayer` in the window overlay layer or owns an `Effects` state.
- `crates/strata-app/src/trash.rs:324-329,516-520` never capture row geometry/icons before calling `app.browser.delete` / `app.browser.delete_permanently` (including parent-column capture when deleting the currently open folder in Columns).
- `crates/strata-app/src/transfer/dock.rs:517-606` tracks no per-`OperationRequestId` pending animation handle to cancel when a deletion docks and reveals a card, fails, or cancels.

## Proposed Fix

1. Mount `strata_components::motion::MotionLayer` in `crates/strata-app/src/shell/` (window overlay) and hold `Effects` on `App` (gated on `app.look.animations`).
2. Capture source row rects/icons and prepare `Dissolve` on permanent-delete confirmation (`trash.rs::delete_confirmed`, including parent-column capture when deleting an open Columns folder) and `Flight` on `move_to_trash`, `restore`, and `undo_last_trash`.
3. Attach pending animation handles to `TrackedOp` in `transfer/dock.rs` keyed by `OperationRequestId`, starting playback on fast completion and discarding them if the operation reveals a progress card/dialog, fails, or is cancelled.
4. Verify against `tests/qa/scenarios/drag_animation/delete-animation-keeps-survivors.jsonl` and `operations/trash/animation` probes (including reduced-motion suppression).

## Resolution

- Added pre-captured window-rect support (`Dissolve::rects` / `.clip`, `Flight::into_target_from_rects` / `Flight::release_from_rects` / `.rows_clip`) in `crates/strata-components/src/motion/` so effects can launch cleanly after `Browser` removes deleted or released rows from listings while still clipping against viewports and tracking live sidebar Trash geometry.
- Added a window-scoped `motion::Motion` part (`crates/strata-app/src/motion/`) mounting `MotionLayer` in `Place::Overlays` (`frame.layer`), wiring `dress_target` onto the sidebar Trash icon, `RowMarks::vanished` for outbound Trash restores, and empty-state deferral during pending and playing permanent-delete dissolves.
- Wired animation preparation into `trash::move_to_trash`, `trash::delete_confirmed` (including parent-column capture when deleting the currently open folder in Columns), `trash::restore::poll`, and `undo::undo_last` (`undo_last_trash`), keyed by `(TabKey, OperationRequestId)`.
- Wired completion playback and cancellation cleanup into `transfer::dock` and `transfer::ProgressDock`, playing only on fast completion (`!revealed && succeeded`) when `look.animations` is enabled and `< 16` items, and discarding cleanly when a progress card/dialog reveals, an operation fails/partially fails/cancels, or its tab closes.

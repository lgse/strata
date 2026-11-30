---
id: DEV-12
title: "Background selection updates during a camera scan scroll List, Icons, and Columns views to the selected photo"
status: fixed
severity: P1
area: devices
source_pass: pass1
category: "Rune Bug"
feature_nodes: [devices/volumes/camera]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-12: Background selection updates during a camera scan scroll List, Icons, and Columns views to the selected photo

## Summary

While a `gphoto2://` camera photo root is progressively scanning, `strata-fs` re-emits `BrowserEvent::SelectionSetChanged { take_focus: false, .. }` as batches arrive and indices shift. Because `crates/strata-app/src/events.rs` lacks `main`'s `!camera_loading` guard, every arriving batch triggers `reveal_cursor(...)` in List, Icons, and Columns views — yanking the viewport back to the selected photo and breaking both mid-scan scrolling and top-of-viewport anchoring when sorted by Name or Modified.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/events.rs:463-468` (`Reader::read_selection`):
    ```rust
    BrowserEvent::SelectionSetChanged {
        depth, take_focus, ..
    } => {
        let reveal = *take_focus || self.browser.active_depth() == Some(*depth);
        self.selection(*depth, reveal, None);
    }
    ```
  - `crates/strata-app/src/pane.rs:404-421` (`Pane::selected`): calls `if reveal { self.reveal_cursor(tx); }` for both List and Icons views.
  - `crates/strata-app/src/columns/mod.rs:353-364` (`Columns::apply_within`): calls `if reveal { self.reveal_cursor(depth, hands.tx); }` for Columns view.
  - Compare with `main` (`src/ui/browser/events/selection.rs:64-74`), which explicitly computes `camera_loading` from `snapshot.loading && snapshot.location.is_camera_photo_root()` and gates scrolling on `change.take_focus || (focused && !camera_loading)`.

## Reproduction Steps

1. Open a `gphoto2://` camera root containing enough photos for multi-batch progressive loading (in List, Icons, or Columns view).
2. Select a photo early during the scan (or sort by Name / Modified so newly arriving photos insert before the selected photo), then scroll away from the selected photo while the camera scan is still loading (`snapshot.loading == true`).
3. Wait for the next progressive camera batch to arrive (`BrowserEvent::SelectionSetChanged { take_focus: false, .. }`).
4. Observe the viewport jumps back to scroll the selected photo into view on every batch.

## Expected vs Actual

- **Expected**: Background `SelectionSetChanged { take_focus: false, .. }` events while `snapshot.loading && snapshot.location.is_camera_photo_root()` update selection indices **without** scrolling the viewport (matching `main` `src/ui/browser/events/selection.rs:64-74` and `src/ui/browser/camera_scroll.rs:10-82`).
- **Actual**: Every progressive camera batch sets `reveal = true` whenever the column is active, calling `reveal_cursor` across List, Icons, and Columns and yanking the user's scroll position.

## Root Cause

- `crates/strata-app/src/events.rs:463-468` (`Reader::read_selection`): sets `reveal = *take_focus || self.browser.active_depth() == Some(*depth)` with no check for whether the column is a loading camera photo root.
- `crates/strata-app/src/pane.rs:418-420` and `crates/strata-app/src/columns/mod.rs:362-364`: honor `reveal` unconditionally by invoking `reveal_cursor(...)`.
- **`main` reference (`53fbf4034`)**: `src/ui/browser/events/selection.rs:64-74` (`settle_selection_focus`).

## Proposed Fix

1. In `crates/strata-app/src/events.rs:463-468`, mirror `main`'s guard:
   ```rust
   BrowserEvent::SelectionSetChanged {
       depth, take_focus, ..
   } => {
       let camera_loading = self
           .browser
           .column_snapshot(*depth)
           .is_some_and(|snapshot| snapshot.loading && snapshot.location.is_camera_photo_root());
       let reveal =
           *take_focus || (self.browser.active_depth() == Some(*depth) && !camera_loading);
       self.selection(*depth, reveal, None);
   }
   ```
2. Add regression tests covering List, Icons, and Columns verifying that `BrowserEvent::SelectionSetChanged { take_focus: false, .. }` on a loading `gphoto2://` root produces `reveal == false` (no `scroll_into_view`), while `take_focus == true` or non-loading camera roots still reveal the cursor normally.

## Resolution

Guarded `BrowserEvent::SelectionSetChanged` in `crates/strata-app/src/events.rs` (`Reader::read_selection`) so active-depth background updates (`take_focus == false`) set `reveal = false` while `snapshot.loading && snapshot.location.is_camera_photo_root()`, preserving explicit `take_focus == true` reveals and post-load/non-camera behavior. Added unit and hosted offscreen regression tests in `crates/strata-app/src/events/tests.rs` covering List, Icons, and Columns views.

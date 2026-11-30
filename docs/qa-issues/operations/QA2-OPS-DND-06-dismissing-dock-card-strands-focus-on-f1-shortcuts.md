---
id: QA2-OPS-DND-06
title: "Dismissing a completed Progress Dock card strands keyboard focus on F1 Shortcuts"
status: fixed
severity: P2
area: operations
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [operations/progress/dock]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-DND-06: Dismissing a completed Progress Dock card strands keyboard focus on F1 Shortcuts

## Summary

Clicking `Complete` (`Dismiss completed notification`) or `X` (`Dismiss notification`) on a completed Progress Dock card unmounts the card without returning keyboard focus to the active file listing. Focus falls onto the footer's `F1 Shortcuts` toggle button (`button#footer-shortcuts`), breaking subsequent file-list keyboard navigation (`Up`/`Down`/`Delete`) and causing `Space`/`Enter` to unexpectedly open the Shortcut Reference panel.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`): after clicking `{"role":"button","name":"Dismiss completed notification"}` on the completed Compression dock card and waiting for `region#dock` to disappear:
    ```text
    AFTER DISMISS focus: button role="toggle button" name="F1 Shortcuts"
    app focused: None focused_pane: None
    ```
  - Source verified at `crates/strata-app/src/transfer/dock.rs:233-237` and `crates/strata-components/src/progress_dock/view.rs:263-267,335-339`.

## Reproduction Steps

1. Trigger any docked operation that produces a completed Progress Dock card (e.g., `Compress…` on a ~24 MB folder) and wait for completion:
   ```json
   {"wait":{"present":{"role":"button","name":"Dismiss completed notification"}},"timeout_ms":20000}
   ```
2. Click the `Complete` button (or the `X` `Dismiss notification` button):
   ```json
   {"click":{"role":"button","name":"Dismiss completed notification"}}
   {"wait":{"absent":{"role":"grouping","name":"Operations"}},"timeout_ms":5000}
   {"query":"tree"}
   ```
3. Inspect focus in the resulting accessibility tree: observe `focus: button role="toggle button" name="F1 Shortcuts"` and `focused_pane: null` instead of the active file listing.

## Expected vs Actual

- **Expected**: Dismissing a Progress Dock card (via `Complete`, `X`, or auto-expiry while focused) returns keyboard focus to the active file listing pane (`shell::view_focus(app)`).
- **Actual**: Focus is dropped from the file listing and stranded on `button#footer-shortcuts` (`F1 Shortcuts`).

## Root Cause

- `crates/strata-components/src/progress_dock/view.rs:263-267,335-339`: Both the `Complete` button and the `X` close button emit `DockIntent::Dismissed(id)` when pressed.
- `crates/strata-app/src/transfer/dock.rs:233-237`:
  ```rust
  fn on_dock_intent(app: &mut App, intent: DockIntent, _: &mut Tx) {
      if let DockIntent::Cancel(op_id) = intent {
          cancel_op(app, op_id);
      }
  }
  ```
  `on_dock_intent` ignores `DockIntent::Dismissed(_)` completely (and drops `tx`), so when the focused button unmounts with the dismissed card, Rune falls focus back to an earlier focusable control (`button#footer-shortcuts` in the footer) instead of restoring `shell::view_focus(app)`.

## Proposed Fix

1. In `crates/strata-app/src/transfer/dock.rs:233-237` (`on_dock_intent`), handle `DockIntent::Dismissed(_)` (and also `DockIntent::Cancel(_)` when the cancel button was focused and no other card takes focus) by restoring focus to the active file view when no modal/dialog is open:
   ```rust
   fn on_dock_intent(app: &mut App, intent: DockIntent, tx: &mut Tx) {
       match intent {
           DockIntent::Cancel(op_id) => cancel_op(app, op_id),
           DockIntent::Dismissed(_) => {
               if !shell::modal_open(app)
                   && let Some(view) = shell::view_focus(app)
               {
                   tx.focus(view, false);
               }
           }
       }
   }
   ```
2. Add an offscreen regression test verifying that clicking `Complete` or `X` on a completed dock card returns focus to the active file listing (not `footer-shortcuts`).

## Resolution

- Added `DockView::return_focus` in `crates/strata-components/src/progress_dock/view.rs` to attach `El::focus_return` on dock cards and enabled `.press_on_return()` on dock card action buttons so both `Enter` and `Space` activate focused controls.
- Updated `crates/strata-app/src/transfer/dock.rs` to pass `shell::view_focus(app)` via `DockView::return_focus` and restore focus to the active file listing via `Tx::return_focus` in `on_dock_intent` for `Dismissed`, `Cancel`, and non-modal `Action` intents when focus was inside the card and no modal is open (preserving pointer vs keyboard focus-ring state).
- Added offscreen regression tests in `crates/strata-app/src/transfer/tests/dock_focus.rs` and component tests in `crates/strata-components/src/progress_dock/tests.rs`.

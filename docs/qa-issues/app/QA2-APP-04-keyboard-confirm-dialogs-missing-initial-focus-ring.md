---
id: QA2-APP-04
title: "Keyboard-opened confirmation dialogs render zero visible focus ring or danger halo on initial confirm button"
status: fixed
severity: P1
area: app
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [app/dialogs, app/accessibility, operations/delete, operations/clipboard/conflicts]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: ["QA2-OPS-DND-01", "QA2-OPS-XFR-01"]
---

# QA2-APP-04: Keyboard-opened confirmation dialogs render zero visible focus ring or danger halo on initial confirm button

## Summary

When destructive or action confirmation dialogs — including `Permanently delete`, `/dev/shm` Trash fallback, Conflict `Replace`, `Run this program?`, and `Completed with errors` — are opened via keyboard (e.g., `Shift+Delete`), the primary button programmatically receives AccessKit `[focused]` state (so pressing `Enter` immediately executes permanent deletion/replacement!), **yet renders with zero visible focus border and zero 3 px danger/accent halo** until the user presses `Left`/`Right`/`Tab`. This is a P1 data-safety and accessibility bug.

*(Consolidates `QA2-OPS-DND-01` and `QA2-OPS-XFR-01`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` against repinned Rune `81d3d067`:
    - Opening `Permanently delete 1 item?` via `{"key":"shift+Delete"}`:
      - AccessKit tree reports `button#delete-confirm-1-primary role="button" name="Permanently delete 1 item" [focused] (645,442 219x24)`.
      - Rendered screenshot `qa2-app-04-initial.png` shows **no focus border and no 3 px danger halo** around `Permanently delete 1 item`.
      - Sending `{"key":"Left"}` then `{"key":"Right"}` keeps focus on the exact same button, and `qa2-app-04-after-arrows.png` immediately shows the red focus border and danger halo.

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"select":{"entry":"todo.txt"}}
   {"key":"shift+Delete"}
   ```
2. Capture screenshot 1 (observe `Permanently delete 1 item` has no visible focus ring or danger halo, even though pressing `Enter` deletes `todo.txt`).
3. Send `{"key":"Left"}` then `{"key":"Right"}` and capture screenshot 2.
4. Compare screenshots: screenshot 2 renders the full red focus border and translucent danger halo on the identical button.

## Expected vs Actual

- **Expected** (`features/app/dialogs.md` `#2049`): A keyboard-opened confirmation dialog immediately displays the keyboard focus ring / 3 px theme-accent or danger halo (at 28% opacity) on the initially focused confirm button so users can see that `Enter` will confirm a destructive action.
- **Actual**: `Action::button` uses `.autofocus()`, which focuses the button programmatically without setting `focus_visible = true`, leaving the focused destructive button visually indistinguishable from an unfocused button until another navigation key is pressed.

## Root Cause

- `crates/strata-components/src/dialog/action.rs:76-82,395-396`:
  ```rust
  let b = b.build(&look.kit).key(self.key.clone()).focus_ring(
      FOCUS_RING_WIDTH,
      0.0,
      ring.alpha(FOCUS_RING_ALPHA),
  );
  if initial { b.autofocus() } else { b }
  ```
  Rune's `.autofocus()` moves focus on mount without propagating keyboard `focus_visible` when the dialog was triggered by keyboard input (contrast `reset_all.rs:21`, which explicitly calls `tx.focus_when_shown(CONFIRM_KEY, tx.focus_visible() || tx.by_keys())`).

## Proposed Fix

- Propagate keyboard-origin focus visibility (`tx.focus_visible() || tx.by_keys()`) when opening `StrataDialog` confirmation dialogs — either by calling `tx.focus_when_shown(initial_key, true)` when keyboard-opened (matching `reset_all.rs:21`) or by passing a `show_focus_ring: bool` flag into `StrataDialog` so `.autofocus()` / modal mount activates `focus_visible` whenever the dialog opened from keyboard input.
- Verify across all `StrataDialog` callers: `Permanently delete`, `/dev/shm` fallback, Conflict `Replace`, `Run this program?`, and `Completed with errors`.
- Add a headless visual/state regression test asserting `focus_visible` is `true` immediately after opening `Permanently delete` via `Shift+Delete`.

## Resolution

- Added `StrataDialog::initial_focus_ring(bool)` (defaulting to `true` for `Tone::Danger` dialogs and `false` otherwise) in `crates/strata-components/src/dialog/action.rs` so dialogs with `initial_focus_ring(true)` promote `!tx.focus_visible()` once on mount (`El::on_mount`) via `tx.focus(key, true)` when prior modality was pointer (such as after `Shift+Delete`, `Delete`, `Ctrl+V`, or asynchronous prompts), without firing on later pointer focus re-entries.
- Opted non-danger confirmation and error dialogs (`trash/dialog.rs`, `error_dialog.rs`, `drop_dialog.rs`) into `.initial_focus_ring(true)`. Chained `tx.focus_when_shown(..., false)` suppression remains preserved on dialogs with `initial_focus_ring(false)` (the default for non-danger dialogs).
- Added headless regression coverage in `crates/strata-components/src/dialog/tests.rs` and `crates/strata-app/src/{trash,conflict_dialog,error_dialog,run}/tests.rs` verifying `focus_visible` on initial open, focus-ring movement on arrow navigation, absence of spurious rings on later pointer focus, and re-promotion on reopen.

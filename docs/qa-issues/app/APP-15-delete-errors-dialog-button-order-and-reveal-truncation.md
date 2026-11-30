---
id: APP-15
title: '"Completed with errors" dialog swaps button order, omits reveal truncation, and wraps instead of stacking'
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/dialogs, operations/trash/delete-errors]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: ["OPS-DND-17 #2"]
---

# APP-15: "Completed with errors" dialog swaps button order, omits reveal truncation, and wraps instead of stacking

## Summary

When a `"Completed with errors"` delete dialog offers both a reveal action (`Show “<name>” in Folder`) and a retry action (`Delete Permanently`), `strata-next` renders the buttons in the swapped order `[Done, Show in Folder, Delete Permanently]` instead of `[Reveal, Done, Retry]`. In addition, long blocker filenames are never middle-ellipsized (~36 chars), causing the reveal button to bloat or protrude outside the modal card, and narrow dialog footers wrap instead of stacking buttons vertically full-width.

*(Consolidates `OPS-DND-17` #2.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/error_dialog.rs:280-283` calls `.action("done", labels.done.clone(), close).secondary_tx(reveal.label.clone(), act_delete_reveal).primary_tx(retry.label.clone(), act_delete_retry)`.
  - `crates/strata-components/src/dialog/action.rs:353-365` lays out `self.actions` before `self.secondary` before `self.primary`, producing `[Done, Show in Folder, Retry]`.
  - `crates/strata-app/src/trash/delete_error.rs:159-166` builds `"Show “%{name}” in Folder"` with no length cap or middle ellipsizing.
  - `crates/strata-components/src/dialog/action.rs:387-393` uses `.flex_wrap().justify_end()` instead of stacking vertically full-width when constrained.

## Reproduction Steps

1. Trigger a partial-delete failure with a blocker filename ~60 characters long (e.g., an undeletable item inside a multi-item Trash/Delete operation so both `reveal` and `retry` actions are present).
2. Inspect the `"Completed with errors"` dialog footer button order and label width.
3. Resize the window narrow enough to constrain the dialog margins.
4. Observe buttons ordered `[Done, Show “<60-char-name>” in Folder, Delete Permanently]`, an un-truncated reveal button overflowing the footer, and wrapped rather than stacked buttons.

## Expected vs Actual

- **Expected** (`main` `src/ui/modal/messages.rs`, `lgse/strata#2837`):
  1. Button order is **`[Reveal, Done, Retry]`** with `Retry` focused.
  2. The reveal button label is capped at ~36 characters wide and middle-ellipsized visually while preserving the full accessible name.
  3. On narrow windows where buttons exceed the dialog footer width, buttons stack vertically full-width.
- **Actual**:
  1. Button order is **`[Done, Reveal, Retry]`**.
  2. `reveal_label` (`trash/delete_error.rs:159-166`) passes the full raw filename with no cap or middle truncation (confirmed in Pass 2 to protrude outside the dialog border).
  3. `dialog/action.rs:387-393` wraps with `.flex_wrap().justify_end()` instead of full-width vertical stacking.

## Root Cause

- `crates/strata-app/src/error_dialog.rs:280-283`: registers `"done"` as `.action(...)` and `reveal` as `.secondary_tx(...)`, inverting the order built by `dialog/action.rs:353-365`.
- `crates/strata-app/src/trash/delete_error.rs:159-166`: does not cap or middle-ellipsize long blocker names, and `dialog/action.rs:68` passes the button label directly to `Button::new` without `max_w` / middle truncation.
- `crates/strata-components/src/dialog/action.rs:387-393`: footer row uses `.flex_wrap()` rather than switching to a full-width column layout when constrained.

## Proposed Fix

- In `crates/strata-app/src/error_dialog.rs:280-283`, put `reveal` in `.action_tx("reveal", ...)` and `done` in `.secondary(labels.done.clone(), close)` so document order is `[Reveal, Done, Retry]` with `Retry` primary/focused.
- Cap and middle-ellipsize the visible reveal label around ~36 characters (while setting `.label(full_label)` for assistive technology) and constrain action button width within the dialog card.
- Update `crates/strata-components/src/dialog/action.rs:387-393` to stack footer action buttons full-width vertically when constrained on narrow windows.
- Add unit tests in `crates/strata-app/src/trash/delete_error/tests.rs` and `crates/strata-components/src/dialog/` asserting `[Reveal, Done, Retry]` order, ~36-char middle ellipsizing, and narrow stacking.

## Resolution

- Fixed delete-failure footer button order in `crates/strata-app/src/error_dialog.rs` so offering both reveal and retry registers `reveal` as `.action_tx("reveal", ...)` and `Done` as `.secondary(...)`, producing `[Reveal, Done, Retry]` with `Retry` primary and focused (matching `main`), while keeping `[Reveal, Close]` and `[Done, Retry]` for the single-action variants.
- Added `action_accessible_label` and `secondary_accessible_label` on `StrataDialog` (and `ErrorAction::accessible_label`) so `crates/strata-app/src/trash/delete_error.rs` keeps the ~36-character middle-ellipsized visible reveal label while preserving the full untruncated blocker name as the button's accessible name.
- Replaced `.flex_wrap()` on `StrataDialog`'s footer in `crates/strata-components/src/dialog/action.rs` with width-aware stacking: when multiple footer buttons would exceed the dialog's inner footer width (narrow window or long labels), the footer switches to a vertical `col()` with full-width buttons in document order, and returns to a horizontal right-aligned row when space permits.
- Added behavioral regression tests in `crates/strata-app/src/error_dialog/tests.rs`, `crates/strata-app/src/trash/delete_error/tests.rs`, and `crates/strata-components/src/dialog/tests.rs`.

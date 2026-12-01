---
id: OPS-DND-17
title: "Columns edge autoscroll activates on non-URI content drops and delete-error reveal button is unclamped"
status: fixed
severity: P3
area: operations
source_pass: pass1
category: "Parity Gap"
feature_nodes: [operations/drag-and-drop/column-autoscroll, operations/drag-and-drop/content-drops, operations/trash/delete-errors]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-DND-17: Columns edge autoscroll activates on non-URI content drops and delete-error reveal button is unclamped

## Summary

Two minor parity divergences exist relative to `main`: (1) in Columns view, accepted non-URI content drops (such as raw images or plain text without `text/uri-list`) leave `strip_refused == None`, enabling edge autoscroll and column highlighting even though `main` restricts Columns edge autoscroll to `FileList` / `text/uri-list` drags; and (2) `Show “<name>” in Folder` in delete-blocker error dialogs passes the full blocker filename verbatim without `main`'s 36-character middle truncation. (Note: live Pass 2 testing showed the unclamped button overflows 143 px outside the modal card, tracked at P1 in `QA2-OPS-DND-03` and `APP-15`.)

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live` (item #2 reproduced live; item #1 verified in source)
- **Evidence**:
  - `crates/strata-app/src/columns/intents.rs:290-303`: `strip_hover` sets `app.columns.strip_refused = (hover == DropHover::Rejecting).then(|| offer.offers(URI_LIST))`. For an accepted non-URI content drop (`hover == DropHover::Accepting`), `strip_refused` is `None`, so `strip_move` (line `298`) enters `strip_over` and drives `app.columns.state.drag_over(at)` (edge autoscroll + column highlight).
  - `crates/strata-app/src/trash/delete_error.rs:159-166` and `crates/strata-app/src/error_dialog.rs:280-291`: `reveal.label` is passed verbatim with no length clamping or middle ellipsizing. Live QA (`ver-ops-dnd`, Rune `81d3d067`) reproduced `button#error-secondary (177,460 687x24)` overflowing `dialog#error-dialog (320,232 560x296)`.

## Reproduction Steps

1. **Columns autoscroll on non-URI content drop**:
   - Open a deep directory path in Columns view so the horizontal strip is scrollable.
   - Drag plain text or raw image content (offering `text/plain` or `image/png` with no `text/uri-list`) near the left/right edge of the Columns strip.
   - Observe that `strip_move` drives horizontal edge autoscroll and column highlighting (diverging from `main`'s `FileList`-only autoscroll).
2. **Unclamped delete-error reveal button**:
   - Trigger a multi-blocker deletion error where the first blocker has a >60-character filename (see `QA2-OPS-DND-03`).
   - Observe `Show “<full 70+ char filename>” in Folder` renders with no middle truncation.

## Expected vs Actual

- **Expected**:
  - On `main` (`src/ui/browser/columns/drag_scroll.rs`), Columns edge autoscroll and strip column highlight trigger only for `FileList` / `text/uri-list` drags (unless intentionally broadened in the spec).
  - On `main` (`src/ui/modal/messages.rs:338-346`), `reveal_button` applies `EllipsizeMode::Middle` and `max_width_chars(36)`.
- **Actual**:
  - Accepted non-URI content drops trigger Columns edge autoscroll.
  - `Show “<name>” in Folder` is unclamped (and overflows outside the dialog card — see `QA2-OPS-DND-03`).

## Root Cause

- `crates/strata-app/src/columns/intents.rs:290-303`: `strip_refused` only records `!offer.offers(URI_LIST)` when `hover == DropHover::Rejecting`, not when an accepted non-URI content drag hovers the strip.
- `crates/strata-app/src/trash/delete_error.rs:159-166` and `crates/strata-app/src/error_dialog.rs:282,288`: No middle-truncation or max-width constraint is applied to `reveal_label` or `StrataDialog`'s secondary action button.

## Proposed Fix

1. Middle-truncate `reveal_label` (or apply `.truncate_middle()` with a ~36-char / dialog-bounded max width on `StrataDialog` action buttons; coordinate with `QA2-OPS-DND-03` and `APP-15`).
2. Decide whether Columns edge autoscroll on non-URI content drops should be kept as an intentional UX improvement (updating `features/operations/drag-and-drop/column-autoscroll.md` and `content-drops.md`) or gated in `columns/intents.rs:290-303` by tracking `strip_uri_list: bool = offer.offers(URI_LIST)` and only calling `state.drag_over(at)` when `strip_uri_list` is true.

## Resolution

- **Columns edge autoscroll gated to URI-list drags**: Replaced `Columns::strip_refused` with `StripHover` (`Idle` / `Accepting { uri_list }` / `Rejecting { uri_list }`) in `crates/strata-app/src/columns/{mod.rs,intents.rs}` and gated `Collection`'s `on_drag_over` forwarding on `drop_files` (`offer.uris.is_some() || offer.offers(URI_LIST)`) in `crates/strata-components/src/collection/element/{state.rs,mod.rs,row.rs}`. Accepted non-URI content drags (such as `image/png` or `text/plain` without `text/uri-list`) no longer drive Columns edge autoscroll or column drop-wash highlighting while remaining accepted and saved when dropped; `text/uri-list` drags continue to drive edge autoscroll and column highlighting as on `main`.
- **Delete-error reveal button clamping**: Confirmed already resolved on `strata-next` by `QA2-OPS-DND-03` (`4f9db969d`) and `APP-15` (`235a82bf1`), which middle-ellipsize blocker filenames to 36 characters in `crates/strata-app/src/trash/delete_error.rs::reveal_label`, preserve the untruncated accessible name, and stack narrow dialog footers cleanly in `crates/strata-components/src/dialog/action.rs`.
- **Regression tests**: Added behavioral tests in `crates/strata-components/src/collection/element/tests/x2.rs`, `crates/strata-app/src/columns/tests/dnd.rs`, and `crates/strata-app/src/trash/delete_error/tests.rs` (including the 3-button mixed-failure dialog with a >60-character blocker filename).

---
id: QA2-OPS-XFR-04
title: "Inline rename validation callout (status#rename-message) paints over the window footer when editing a row near the bottom of the pane"
status: fixed
severity: P2
area: operations
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [operations/rename, operations/rename/typed-paths]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-XFR-04: Inline rename validation callout (`status#rename-message`) paints over the window footer when editing a row near the bottom of the pane

## Summary

When inline-renaming a row near the bottom of a file pane and triggering a validation error (e.g., typing `foo/` on an existing file), the `status#rename-message` callout anchors below the input field and paints directly on top of `group#footer`, covering the footer's `"F1 Shortcuts"` / item-count status text and overflowing past the column's right edge.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on repinned Rune `81d3d067` (confirming Rune `r520`'s `anchor_with` fix in `rune-kit` did **not** change this, because `RenameEditor::message_el` uses raw `El::anchored` directly against full window bounds rather than the pane viewport above the 32 px footer):
    ```text
    text-input#rename-field role="text" name="Rename" description="An existing file can’t become a folder" text="foo/" [focused] (68,287 251x16)
    group#footer role="panel" (0,308 520x32)
    status#rename-message role="status bar" name="An existing file can’t become a folder" (68,305 263x16)
      label#rename-message-text role="label" name="An existing file can’t become a folder" (74,307 251x12)
    ```
    `status#rename-message` occupies `y: 305..321`, overlapping `group#footer` (`y: 308..340`), and spans `x: 68..331` past the `251 px` field right edge (`x: 68..319`).
  - Verified in `crates/strata-components/src/rename/editor.rs:219-243`.

## Reproduction Steps

1. Start Strata in Columns view in a directory with ~15+ entries so the last file scrolls to the bottom of the pane.
2. Resize to `520×340`, select the bottom file, press `F2`, and type `foo/`:
   ```json
   {"resize":{"width":520,"height":340}}
   {"select":{"entry":"very_long_filename_that_exceeds_normal_column_widths_to_test_truncation_and_rename_field_overflow_1234567890.txt"}}
   {"key":"F2"}
   {"wait":{"field":{"focused":true}},"message":"bottom rename"}
   {"key":"ctrl+a"}
   {"type":"foo/"}
   {"query":"tree"}
   ```
3. Compare the bounds of `status#rename-message` and `group#footer`.

## Expected vs Actual

- **Expected**: When the rename field sits near the bottom of the file-pane viewport above the 32 px window footer, `status#rename-message` flips **above** the rename field (`Side::Top`) so it never paints over `group#footer`, and wraps/clamps within the available width.
- **Actual**: `status#rename-message` remains anchored below (`Side::Bottom`) whenever `y + height <= window_height`, painting directly over `group#footer` (`y: 305..321` over `y: 308..340`) and extending past the column's right edge.

## Root Cause

- `crates/strata-components/src/rename/editor.rs:219-243` (`message_el`) mounts the callout at the window overlay layer with:
  ```rust
  col()
      .key(MESSAGE)
      .anchored(FIELD, Side::Bottom, Align::Start, look.space.xxs)
  ```
- `El::anchored` flips from `Side::Bottom` to `Side::Top` only when the surface would clip past the **entire window** bottom edge (`y = 340`), unaware of the 32 px `group#footer` below the file pane (`y = 308..340`), and `message_el` sets no `max_w` / `.wrap()` to keep long messages inside narrow panes.

## Proposed Fix

- Constrain or reserve bottom clearance for `status#rename-message` so it flips to `Side::Top` whenever placing it below `FIELD` would encroach on the footer (e.g., pass the pane/body viewport bottom or mount/fit within the body container above `group#footer`, or compute preferred `Side::Top` when `field_bottom + gap + message_height > body_bottom`), and add `.wrap()` / `max_w` clamping so long validation messages stay inside narrow windows/columns.
- Add an offscreen regression test in `crates/strata-components/src/rename/tests.rs` (or `crates/strata-app/src/rename/tests.rs`) editing a bottom row in a `520×340` window and asserting `status#rename-message`'s bottom edge stays `<= group#footer`'s top edge.

## Resolution

- Added `RenameEditor::message_boundary` and updated `message_el` in `crates/strata-components/src/rename/editor.rs` to use `El::anchored_fit`, optional `El::anchored_in(boundary)`, `.min_w(0.0)`, and `.wrap_anywhere()` on `status#rename-message` so the callout flips above `text-input#rename-field` before encroaching on the boundary bottom and wraps cleanly inside narrow panes.
- Bound `strata-app`'s rename editor to `shell::files_boundary(app)` (`preview-files` inside the preview split, or `body-files` when no drawer wraps the view), keeping `status#rename-message` above `group#footer` and inside the files pane across Columns, List, and Icons views (for both `F2` rename and inline new-item naming).
- Added unit and offscreen regression tests in `crates/strata-components/src/rename/tests.rs` and `crates/strata-app/src/rename/tests.rs`.

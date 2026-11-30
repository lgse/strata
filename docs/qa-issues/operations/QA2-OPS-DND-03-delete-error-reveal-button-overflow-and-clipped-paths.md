---
id: QA2-OPS-DND-03
title: "Completed with errors dialog overflows Show in Folder button outside the modal and clips long blocker paths"
status: fixed
severity: P1
area: operations
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [operations/trash/delete-errors, app/dialogs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-DND-03: Completed with errors dialog overflows Show in Folder button outside the modal and clips long blocker paths

## Summary

In the `"Completed with errors"` delete-blocker dialog, a long `Show “<name>” in Folder` button renders wider than the 560 px dialog and protrudes 143 px outside the left edge of the modal card over the blurred backdrop (and off the left edge of the application window at 460 px width). In the dialog body, long unspaced blocker paths also force the leading `•` bullet onto its own orphan line and hard-clip the tail of the filename off the dialog's right border. *(Escalation of Pass 1 `OPS-DND-17` #2 and `APP-15`, plus new body text clipping.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`, screenshot `ver-err-two-blockers.png`) AccessKit tree:
    ```text
    dialog#error-dialog role="dialog" name="Completed with errors" description="Some items could not be processed" (320,232 560x296)
      scroll-view#error-body role="scroll pane" (320,296 560x152)
        label role="label" name="2 items could not be deleted. The remaining items were processed.\n\n• blk1/sub1/very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt: Permission denied\n\n• blk2/sub2/second_blocker.txt: Permission denied" (336,308 528x140)
      button#error-secondary role="button" name="Show “very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt” in Folder" (177,460 687x24)
      default-button#error-primary role="button" name="Close" [focused] (801,492 63x24)
    ```
  - `button#error-secondary` starts at `x=177` (width `687 px`), protruding **143 px** past the modal's left edge (`x=320`).
  - Visually in `ver-err-two-blockers.png`, `•` sits alone on its own line above `blk1/sub1/very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz`, and `_end.txt:` is hard-clipped past the right dialog border.

## Reproduction Steps

1. Create two unwriteable blocker folders where the first blocker has a long filename:
   ```bash
   mkdir -p "$FIXTURE/blk1/sub1" "$FIXTURE/blk2/sub2"
   echo x > "$FIXTURE/blk1/sub1/very_long_blocker_name_0123456789_abcdefghijklmnopqrstuvwxyz_end.txt"
   echo y > "$FIXTURE/blk2/sub2/second_blocker.txt"
   chmod 500 "$FIXTURE/blk1/sub1" "$FIXTURE/blk2/sub2"
   ```
2. Select both `blk1` and `blk2`, press `Shift+Delete`, confirm with `Return`, and wait for `"Completed with errors"`:
   ```json
   {"select":{"entry":"blk1"}}
   {"click":{"entry":"blk2"},"mods":["ctrl"]}
   {"key":"shift+Delete"}
   {"wait":{"dialog":true}}
   {"key":"Return"}
   {"wait":{"dialog":"Completed with errors"}}
   {"query":"tree"}
   ```
3. Inspect the dialog bounds vs `button#error-secondary` bounds, and resize to `{"resize":{"width":460,"height":420}}`.

## Expected vs Actual

- **Expected**: On `main` (`src/ui/modal/messages.rs:338-346`), `Show “<name>” in Folder` middle-ellipsizes to ~36 chars and stays strictly inside the dialog footer; long unspaced error paths wrap cleanly (breaking at `/` or character boundaries) without orphaning `•` or clipping text off the right edge.
- **Actual**: `button#error-secondary` grows to `687 px` wide and punches `143 px` outside the left edge of the `560 px` modal card (and off-window at `460×420`), while long blocker paths orphan `•` and clip off the right edge of the dialog.

## Root Cause

- `crates/strata-app/src/trash/delete_error.rs:159-166` (`reveal_label`) and `crates/strata-app/src/error_dialog.rs:280-291`: Pass the full untruncated `Show “<name>” in Folder` string to `StrataDialog::secondary_tx`.
- `crates/strata-components/src/dialog/action.rs:387-393`: The dialog footer `row().w_full().flex_wrap().justify_end()` places an unbounded button child with `justify_end()`, so any button wider than the dialog overflows to the **left** outside the card.
- `crates/strata-components/src/dialog/action.rs:519-525` (`paragraph`): Uses `text(keep_words_whole(message)).wrap()` (word-boundary wrap only, no break-anywhere / path-segment wrap fallback), causing unspaced long paths to break after `"• "` (orphaning `•`) and then overflow/clip past the right edge of the 528 px body.

## Proposed Fix

1. Clamp/middle-ellipsize the blocker name in `crates/strata-app/src/trash/delete_error.rs::reveal_label` (or enforce `max_w` + `.truncate_middle()` on `StrataDialog` action buttons in `dialog/action.rs:387-402`) so no dialog button can ever exceed the dialog's inner footer width (matching `main`'s 36-char clamp and resolving `APP-15` / `OPS-DND-17` #2).
2. In `crates/strata-components/src/dialog/action.rs:519-525` (`paragraph`), enable break-anywhere fallback wrapping (or insert break opportunities after `/`) and ensure bullet items stay attached to their first line so unspaced paths wrap inside the dialog body without orphaning `•` or clipping.
3. Add a layout assertion test checking `button.x >= dialog.x && button.x + button.w <= dialog.x + dialog.w` and zero horizontal body overflow for a 100-character blocker filename at both `1200×760` and `460×420`.

## Resolution

- Middle-ellipsized long blocker filenames to 36 characters (UTF-8 character-safe via `strata_components::location_bar::elide_middle`) inside `crates/strata-app/src/trash/delete_error.rs::reveal_label` before interpolating into `"Show “%{name}” in Folder"`, keeping the button concise and readable alongside `StrataDialog`'s button wrapping/containment.
- Updated `crates/strata-components/src/dialog/action.rs::paragraph` to use `.wrap_anywhere().w_full()` and attach leading `"• "` bullets via a non-breaking space (`attach_leading_bullets` in `dialog/text.rs`) while preserving the unmodified message as the accessible label, so long unspaced blocker paths wrap cleanly within the dialog body without orphaning `•` or clipping past the right border.
- Added behavioral and layout regression tests in `crates/strata-components/src/dialog/tests.rs` and `crates/strata-app/src/trash/delete_error/tests.rs` covering `reveal_label` ASCII/UTF-8 truncation, bullet attachment and wrapping, zero horizontal overflow, button containment, and clicking `Show “…” in Folder` at both `1200×760` and `460×420`.

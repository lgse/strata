---
id: QA2-APP-02
title: "StrataDialog buttons stay 24px tall, overflow 200px outside card, and header icon bursts bezel at large text_size"
status: fixed
severity: P1
area: app
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [app/dialogs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-APP-02: StrataDialog buttons stay 24px tall, overflow 200px outside card, and header icon bursts bezel at large text_size

## Summary

At large `text_size` values (`32`–`48`), `StrataDialog` action buttons remain fixed at `24 px` height while their label text scales up, causing text to spill vertically above/below the button pills and collide across wrapped rows. Worse, long button labels (such as `Permanently delete 1 item` at `744 px` wide inside a `560 px` dialog) overflow up to `200 px` past the left border of the dialog card, and the header icon scales past its fixed `ICON_BOX` bezel and collides with the title text.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` with `--pref text_size=48` on Rune `81d3d067`:
    ```text
    dialog#delete-confirm-1-dialog role="dialog" name="Permanently delete 1 item?" description="1 item · 12 B will be permanently deleted" (320,12 560x736)
      button#delete-confirm-1-secondary role="button" name="Cancel" (667,680 197x24)
      button#delete-confirm-1-primary role="button" name="Permanently delete 1 item" [focused] (120,712 744x24)
    ```
    `delete-confirm-1-primary` starts at `x=120` inside a dialog starting at `x=320` (**200 px outside the left dialog edge**) and stays `24 px` tall (`32 px` row pitch for `48 px` text).

## Reproduction Steps

1. Launch Strata with `--pref text_size=32` or `--pref text_size=48` via `qa-drive.sh`:
   ```json
   {"select":{"entry":"todo.txt"}}
   {"key":"shift+Delete"}
   {"query":"tree"}
   ```
2. Capture a screenshot and inspect the bounds of `dialog#delete-confirm-1-dialog`, `button#delete-confirm-1-secondary`, and `button#delete-confirm-1-primary`.
3. Observe fixed `24 px` button heights, vertical text collision across wrapped rows, `200 px` horizontal overflow outside the dialog card, and the header icon overflowing its square bezel.

## Expected vs Actual

- **Expected**: Dialog button heights and the header icon bezel (`ICON_BOX`) scale proportionally with `text_size` / `look.kit.ty.ui` and `look.icon_size.lg`, and dialog buttons stay strictly constrained within the dialog card's width (wrapping text or ellipsizing/stacking with adequate vertical spacing).
- **Actual**: Buttons remain hardcoded at `24 px` height and unconstrained in width (spilling `200 px` outside the dialog card at `text_size=48`), while `el().size(ICON_BOX, ICON_BOX)` clips/clashes with the scaled `look.icon_size.lg` icon.

## Root Cause

- `crates/strata-components/src/dialog/action.rs:509-515`: `el().size(ICON_BOX, ICON_BOX)` uses a fixed pixel constant while wrapping `icon(look.icon(name), look.icon_size.lg)` which scales with `text_size`.
- `crates/strata-components/src/dialog/action.rs:68,387-396`: `rune_kit::Button` height is not scaled with `text_size` (stays `24 px`), and the footer row (`row().w_full().flex_wrap().justify_end()`) places no `max_w` / `min_w(0.0)` / text wrapping constraint on child buttons inside the fixed-width `560 px` dialog card.

## Proposed Fix

- Scale `ICON_BOX` dynamically from `look.icon_size.lg` (e.g., `(look.icon_size.lg + 16.0).max(ICON_BOX)`) in `crates/strata-components/src/dialog/action.rs:509-515`.
- Ensure `Button` / `StrataDialog` action buttons scale their vertical padding/min-height with `look.kit.ty.ui.size` (or `look.frame.control`) and constrain button widths to the dialog's inner width (`max_w` / `min_w(0.0)` with text wrapping or truncation) so buttons never protrude outside the dialog card.
- Add a layout regression test in `crates/strata-components/src/dialog/` at `text_size = 32` and `text_size = 48` asserting every button rect lies strictly inside the dialog rect and `button.h >= font_size`.

## Resolution

- Scaled `Kit::metrics.button` proportionally with the typography scale factor in `strata-kit` (`Look::apply_params`), keeping button radii synchronized with `radius.*` token overrides.
- Scaled `StrataDialog`'s header icon bezel dynamically from `look.icon_size.lg` (`(look.icon_size.lg + 2.0 * look.space.md).max(ICON_BOX)`) so the icon stays centered inside its bezel without colliding with the title.
- Updated `StrataDialog` action buttons to scale minimum height and vertical padding with the scaled label metrics, allow shrinking within the footer row, and wrap/clamp long button labels (`wrap_anywhere().max_lines(2)`) so buttons never protrude outside the dialog card or overlap across wrapped rows.
- Added offscreen Rune layout and interaction regression tests in `crates/strata-components/src/dialog/tests.rs` and `crates/strata-kit/src/shape/tests.rs` covering `text_size` `13`, `14`, `24`, `32`, and `48`.

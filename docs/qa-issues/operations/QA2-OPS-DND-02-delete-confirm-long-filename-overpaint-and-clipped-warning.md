---
id: QA2-OPS-DND-02
title: "Deletion confirmation overpaints long filenames over size column and clips or hides warning text"
status: fixed
severity: P1
area: operations
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [operations/trash, operations/delete]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-OPS-DND-02: Deletion confirmation overpaints long filenames over size column and clips or hides warning text

## Summary

In deletion confirmation dialogs (`Shift+Delete`, `/dev/shm` no-Trash fallback, and 10xer `d`), long filenames render with `.single_line()` and no truncation or clipping, painting directly on top of the right-aligned size label (`5 B`) and bleeding all the way to the dialog's right border. Additionally, because the item list sits directly inside the dialog's body without its own 256 px scroll viewport, selecting 25+ items slices the mandatory `"These items will be permanently deleted. This action cannot be undone."` warning horizontally in half at `1200×760` and pushes it completely out of view at `440×420`. *(Escalation of Pass 1 `OPS-DND-15` based on live rendering.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-ops-dnd`, Rune `81d3d067`, screenshot `ver-del-confirm-normal.png`): `"Permanently delete 27 items?"` visibly overpaints `very_long_filename_0123456789_abcdefghijklmnopqrstuvwxyz_ABCDEFGHIJKLM` straight over `5 B` right to the dialog's right border, and horizontally slices `"These items will be permanently deleted. This action cannot be"` in half just above the footer buttons.
  - AccessKit geometry confirms `dialog#delete-confirm-*-dialog (320,12 560x736)` with `group#delete-confirm-*-items (336,88 528x592)` consuming nearly the entire `scroll-view#delete-confirm-*-body`.
  - Source verified at `crates/strata-app/src/trash/dialog.rs:116-152`.

## Reproduction Steps

1. Create a folder `edge_del` with a 120-character filename plus 25+ additional items:
   ```bash
   mkdir -p "$FIXTURE/edge_del/sub_folder"
   echo "long" > "$FIXTURE/edge_del/very_long_filename_0123456789_abcdefghijklmnopqrstuvwxyz_ABCDEFGHIJKLMNOPQRSTUVWXYZ_0123456789_extra_tail_segment.txt"
   for i in $(seq -w 1 25); do echo "item $i" > "$FIXTURE/edge_del/item_$i.txt"; done
   ```
2. Open `edge_del`, select all items, and press `Shift+Delete`:
   ```json
   {"select":{"entry":"edge_del"}}
   {"wait":{"entry":"item_01.txt","dir":"edge_del"}}
   {"select":{"entry":"item_01.txt","dir":"edge_del"}}
   {"key":"ctrl+a"}
   {"key":"shift+Delete"}
   {"wait":{"dialog":true}}
   ```
3. Take a screenshot at `1200×760`, then resize to `{"resize":{"width":440,"height":420}}` and take another screenshot.
4. Observe the long filename painting over `5 B` and the permanent-deletion warning text being clipped in half (at `1200×760`) or pushed completely off-screen (at `440×420`).

## Expected vs Actual

- **Expected**: Filenames middle-ellipsize cleanly before the right-aligned size column with zero overlap, and the item list scrolls inside its own max-256 px rounded container so the safety warning paragraph always remains fully visible above the footer buttons at both normal and narrow window sizes.
- **Actual**: Long filenames paint directly across `5 B` to the dialog border with no ellipsis, and 25+ items expand the list box to ~592 px height, clipping or hiding the `"cannot be undone"` safety warning.

## Root Cause

- `crates/strata-app/src/trash/dialog.rs:116-134` (`item_row`):
  ```rust
  let name = rune::text(entry.display_name.clone())
      .font(kit.ty.ui)
      .color(kit.c.text_base)
      .single_line()
      .grow(1.0)
      .min_w(0.0)
      .description(entry.location.display_path());
  ```
  `.single_line()` prevents line wrapping without enabling `.truncate_middle()` or clipping, so unbreakable long text overflows its flex box straight over the adjacent `size` sibling.
- `crates/strata-app/src/trash/dialog.rs:137-152` (`item_list`): Returns a bare unbounded `rune::col()` inside `StrataDialog`'s single outer scroll view, allowing 27+ rows to push the subsequent `.message(paragraph)` safety warning below the visible fold.

## Proposed Fix

1. In `crates/strata-app/src/trash/dialog.rs:119-128`, replace `.single_line()` with `.truncate_middle()` on `name` (keeping `.grow(1.0).min_w(0.0)`) and ensure `size` does not shrink (`.shrink(0.0)` / single-line) so filename and size can never collide.
2. In `crates/strata-app/src/trash/dialog.rs:137-152`, place the item rows inside a bounded scrollable rounded container (`max_h(256.0)`, `scroll(...)`, `clip()`, `radius(look.round(3.0))`, subtle fill/padding, plus 16 px entry icons per `OPS-DND-15`) so the warning paragraphs below the list stay visible without scrolling.
3. Add a layout regression test verifying (a) `name` bounds never overlap `size` bounds for a 120-character filename, and (b) the `"cannot be undone"` warning label stays fully inside the dialog viewport for 27+ items at `1200×760` and `440×420`.

## Resolution

- Replaced the no-op `.single_line()` call on deletion confirmation row filenames in `crates/strata-app/src/trash/dialog.rs` with `.truncate_middle()` (with `.grow(1.0).min_w(0.0)` and non-shrinking size metadata) and added the 16 px entry icon per row so long filenames middle-ellipsize cleanly without colliding with the size column.
- Placed the item rows inside a tinted, rounded (`look.round(3.0)`), clipped vertical scroll viewport capped at `256.0` px with a 1-row minimum height floor and a `Kit` scrollbar, and added `StrataDialog::flex_body(true)` in `crates/strata-components/src/dialog/action.rs` so the item list flex-shrinks cleanly on short viewports (`440×420`) while keeping the dialog body clipped and scrollable at large text sizes (`24`/`48`).
- Added offscreen Rune rendering and interaction tests in `crates/strata-app/src/trash/dialog/tests.rs` and `crates/strata-components/src/dialog/tests.rs` covering 120-character filename truncation, 27-item list scrolling, warning visibility at `1200×760` and `440×420`, single-item compactness, `TrashUnavailable` multi-paragraph warnings, and large `text_size` (`24`/`48`) overflow containment.

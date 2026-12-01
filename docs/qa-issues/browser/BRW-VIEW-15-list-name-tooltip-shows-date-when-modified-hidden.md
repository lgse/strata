---
id: BRW-VIEW-15
title: "List Name cell tooltip includes the modified date when the Modified column is hidden"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes/entry-tooltips, browser/view-modes/list]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-15: List Name cell tooltip includes the modified date when the Modified column is hidden

## Summary

In `main`, List view's **Name** cell hover tooltip never includes the modified date — even when the **Modified** column is hidden — and non-truncated names show no tooltip at all. In `strata-next`, `list/columns.rs` flips `include_date` to `true` whenever the **Modified** column is hidden, causing even short, non-truncated filenames in List view to display a two-line `name\ndate` tooltip.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): Switched to List view (`Ctrl+3`), opened **Columns**, unchecked **Modified**, dismissed the menu, and hovered short non-truncated `Alpha.csv` for 600 ms. Screenshot `ver-brw-view-15-list-mod-hidden.png` shows the tooltip `"Alpha.csv\nNov 14, 2023"` popping up over the non-truncated row.
  - Source verified at `crates/strata-app/src/list/columns.rs:144-152`:
    ```rust
    let include_date = !app.list.layout.is_visible(&id(ListColumnId::Modified));
    ```
    (explicitly covered by `crates/strata-app/src/list/tests/tooltips.rs:206-255`).

## Reproduction Steps

1. Switch to **List** view (`{"key":"ctrl+3"}`).
2. Open the **Columns** popover (`{"click":{"role":"button","name":"Columns"}}`) and uncheck **Modified** (`{"click":{"role":"check menu item","name":"Modified"}}`).
3. Dismiss the menu (`{"key":"Escape"}`) and hover a short, non-truncated filename (`{"move":{"entry":"Alpha.csv"}}`, `{"sleep":600}`).
4. Observe that a tooltip showing `"Alpha.csv\n<modified date>"` appears, whereas in `main` no tooltip appears on non-truncated names and truncated names show only the full filename.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser_modes/list_pane.rs:525-537`): List Name cells pass `None` for the modified date unconditionally; non-truncated filenames show no tooltip, and truncated filenames show only the full filename regardless of whether the Modified column is visible.
- **Actual**: Hiding the Modified column enables modified-date tooltips on every List Name cell, including non-truncated filenames.

## Root Cause

- `crates/strata-app/src/list/columns.rs:144-152` (`row_tooltip`): computes `let include_date = !app.list.layout.is_visible(&id(ListColumnId::Modified));` and passes it into `details::entry_tooltip(...)`, diverging from `main`'s `src/ui/browser_modes/list_pane.rs:525-537` (`name_text(&name, name_label.layout().is_ellipsized(), None)`).

## Proposed Fix

- Confirm whether this behavioral divergence is intentional product direction or should be reverted for `main` parity (`browser/view-modes/list` probe: *"Hide the Modified column, then rest on a truncated name"*).
- If reverting to `main` parity: pass `false` for `include_date` in `crates/strata-app/src/list/columns.rs:149` and update the assertions in `crates/strata-app/src/list/tests/tooltips.rs:206-255`.
- If keeping intentionally: update the feature map node `features/browser/view-modes/entry-tooltips.md` and `list/index.md` upon merge.

## Resolution

- Updated `row_tooltip` in `crates/strata-app/src/list/columns.rs` to call `details::entry_tooltip_text(rcx.entry.shown_name(), truncated(), None)` directly, matching `main`'s `src/ui/browser_modes/list_pane.rs`: List Name cell tooltips never include the modified date regardless of Modified column visibility, non-truncated filenames show no tooltip, and truncated filenames show only the full filename.
- Preserved `cells_version` and the 30 s relative-date ticker in `list/columns.rs` and `list/part.rs` for the `Modified` and `Created` cells.
- Updated `crates/strata-app/src/list/tests/tooltips.rs` to assert that hiding the Modified column adds no tooltip to non-truncated filenames and shows only the full filename on truncated names (even across live date-format changes), and updated the List tooltip-suppression tests to exercise truncated filenames.

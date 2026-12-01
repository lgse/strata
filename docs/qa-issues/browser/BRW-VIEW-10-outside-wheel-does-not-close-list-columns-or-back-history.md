---
id: BRW-VIEW-10
title: "Outside wheel ticks do not close and forward through the List Columns popover or Back history panel"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/scrolling, browser/view-modes/list/column-layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: ["anomalyco/rune#2849"]
consolidated_ids: []
---

# BRW-VIEW-10: Outside wheel ticks do not close and forward through the List Columns popover or Back history panel

## Summary

In `main`, all five browser popovers — **Sort by**, **Appearance**, **Icons Thumbnail size**, **List Columns**, and **Back history** — dismiss on an outside mouse-wheel tick and forward that wheel tick to the listing under the pointer (while wheeling over the sidebar or chrome only closes the panel). In `strata-next`, `popover::Plain` implements this for Sort by, Appearance, and Thumbnail size, but **List Columns** (built on `rune_kit::Menu`) and **Back history** (built on `strata_components::ContextMenu`) stay open and swallow outside wheel events.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): In List view inside scrollable `tall/` (70 entries), opened the **Columns** popover (`{"click":{"role":"button","name":"Columns"}}`) and sent `{"wheel":{"viewport":null},"clicks":4,"direction":"down"}`. Element snapshot confirmed:
    `BRW-VIEW-10 AFTER-WHEEL-LIST-COLS still_open: True rows_scroll: [None, None]` — `list-columns-menu-menu` remained open and `rows` did not scroll at all.
  - Source verified at `8c235cb5c` + Rune `81d3d067`:
    - `crates/strata-components/src/list_table/menu.rs:97-139` uses `rune_kit::Menu` / `context_menu`; Rune `81d3d067` `crates/rune-kit/src/overlays/` still does NOT expose `El::modal_wheel_outside` (blocked upstream by `anomalyco/rune#2849`).
    - `crates/strata-app/src/pane_header/mod.rs:244-255` renders Back history with `strata_components::ContextMenu`, whose scrim at `crates/strata-components/src/context_menu/view.rs:193-206` attaches only `.on_press_tx` and `.on_secondary_press` with no `.on_wheel` / `modal_wheel_outside` forwarding (Strata-fixable today because core Rune already has `El::modal_wheel_outside(true)`).

## Reproduction Steps

1. Open a scrollable folder (`tall/` with 70 files) in **List** view (`Ctrl+3`).
2. Click the **Columns** header button (`{"click":{"role":"button","name":"Columns"}}`).
3. Wheel down over the file list viewport (`{"wheel":{"viewport":null},"clicks":4,"direction":"down"}`).
4. Observe that the List Columns menu stays open and the file list does not scroll.
5. Repeat after opening the **Back history** menu (long-pressing or right-clicking the enabled Back button) and wheeling over the listing.

## Expected vs Actual

- **Expected** (`main` `src/ui/scrolling/popover.rs:7`, `src/ui/browser_modes/column_options.rs:25`, `src/ui/browser/pane_header.rs:149`): A wheel tick outside either panel closes the panel and forwards the tick to the listing viewport under the pointer (or simply closes the panel when the pointer is over the sidebar/chrome).
- **Actual**: Both **List Columns** and **Back history** stay open and consume/block the outside wheel tick.

## Root Cause

- **List Columns**: `crates/strata-components/src/list_table/menu.rs:97-139` delegates to `rune_kit::Menu` / `rune_kit::context_menu`, which constructs its modal internally via `dismissal_tx` without exposing `El::modal_wheel_outside(bool)` (`anomalyco/rune#2849`, still absent in Rune `81d3d067`).
- **Back history**: `crates/strata-app/src/pane_header/mod.rs:244-255` uses `strata_components::ContextMenu`, whose scrim in `crates/strata-components/src/context_menu/view.rs:193-206` handles only presses (`on_press_tx`, `on_secondary_press`) and never handles outside wheel dismissal/forwarding like `crates/strata-app/src/popover.rs:135-168` (`popover::Plain`).

## Proposed Fix

- **Back history (fixable immediately in Strata)**: Add an opt-in outside-wheel dismiss + listing-viewport handoff (matching `popover::Plain`'s scrim + `hand_off` or `El::modal_wheel_outside(true)`) to `strata_components::ContextMenu` and enable it on `"pane-history"` in `crates/strata-app/src/pane_header/mod.rs:245`.
- **List Columns**: Either wait for `anomalyco/rune#2849` (`.modal_wheel_outside(true)` on `rune_kit::Menu`) or migrate List Columns onto `popover::Plain` / `strata_components::ContextMenu` with outside-wheel forwarding so it also gains accessible naming (`QA2-BRW-VIEW-06`) and scaled row heights (`QA2-BRW-VIEW-02`).
- Add offscreen tests wheeling over the listing vs over the sidebar while all 5 popovers are open.

## Resolution

- Added `strata_components::scroll::WheelHandoff`, a reusable non-modal scrim helper that dismisses an overlay on outside non-momentum wheel ticks, forwards ticks over target listing viewports via `El::wheel_scrolls`, and consumes ticks over other regions (such as the sidebar or chrome) without scrolling them.
- Added opt-in `ContextMenu::wheel_handoff` in `strata-components` and enabled it on the Back history menu (`"pane-history"`) in `crates/strata-app/src/pane_header/mod.rs` (leaving standard file/folder/sidebar context menus unchanged).
- Migrated List Columns (`crates/strata-components/src/list_table/menu.rs`) off `rune_kit::Menu` onto a non-modal menu surface with `WheelHandoff`, accessible naming, scaled `PopupRowMetrics` row heights, and focus return, wired for both the Columns header button and column-headings right-click / Customize columns paths (`crates/strata-app/src/list/`).
- Added behavioral regression tests in `crates/strata-components/src/context_menu/tests.rs`, `crates/strata-components/src/list_table/tests/runtime.rs`, `crates/strata-app/src/pane_header/tests.rs`, and `crates/strata-app/src/list/tests/menu.rs`.

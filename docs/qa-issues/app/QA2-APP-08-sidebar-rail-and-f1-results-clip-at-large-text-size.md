---
id: QA2-APP-08
title: "Collapsed sidebar rail stays 32px wide (slicing icons) and F1 results collapse to half a line at large text_size"
status: fixed
severity: P2
area: app
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [app/window, browser/sidebar/rail, app/shortcut-reference]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-APP-08: Collapsed sidebar rail stays 32px wide (slicing icons) and F1 results collapse to half a line at large text_size

## Summary

At large `text_size` values (`32`–`48`), two core chrome layouts break: the collapsed sidebar rail stays hardcoded at `32 px` wide (`ICON_BOX = 16.0`) while sidebar icons scale up with `text_size`, slicing every rail icon (`Home`, `Trash`, `Network`, `Desktop`) in half horizontally; and the F1 Shortcut Reference header, multi-row wrapped category pills, and multi-line bottom note consume almost the entire `760 px` window height, squeezing the results table down to `137 px` (showing less than half of one shortcut row and zero key chips).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` with `--pref text_size=48` at `1200×760` on Rune `81d3d067`:
    ```text
    scroll-view#sidebar-scroll role="scroll pane" (0,97 32x566)
      button#sidebar-place-home role="button" name="Home" (4,101 24x89)
    tab-list#shortcuts-categories role="page tab list" (12,225 1176x303)
    table#shortcuts-results role="table" (12,385 1176x137)
      row#shortcuts-row-0-0 role="table row" name="Move between items ↑ / ↓" (28,487 1144x152)
    ```
    The rail remains `32 px` wide for `89 px`-tall scaled rows, and the F1 results viewport is crushed to `137 px` tall with `shortcuts-row-0-0` starting at `y=487` inside a table ending at `y=522` (only `35 px` visible out of a `152 px` row — zero key chips visible).
  - Source verified in `crates/strata-kit/src/slots/sidebar.rs:12,94-99` (`ICON_BOX = 16.0` constant in `rail_width`) and `crates/strata-components/src/footer/reference/view.rs:226,323-336`.

## Reproduction Steps

1. Launch Strata with `--pref text_size=48` via `qa-drive.sh`:
   ```json
   {"query":"tree"}
   ```
   Observe `scroll-view#sidebar-scroll` is `32 px` wide while scaled rail buttons are `24×89` (slicing icons horizontally).
2. Press `{"key":"F1"}` and query `tree` / take a screenshot.
3. Observe `tab-list#shortcuts-categories` consumes ~303 px, pushing `table#shortcuts-results` down to `137 px` height with less than half of the first row and zero key chips visible.

## Expected vs Actual

- **Expected**:
  1. The collapsed sidebar rail width scales with `look.icon_size.sm` so rail icons are never sliced horizontally at large `text_size`.
  2. In F1 Shortcut Reference, compact category pills scale their height with `text_size` while keeping the header/categories/footer compact (or scrollable together) so the results table retains usable height and visible key chips at `text_size=48`.
- **Actual**:
  1. `rail_width(look)` computes `16.0 + 2 * (4.0 + look.space.xs) = 32.0`, slicing scaled sidebar icons in half.
  2. F1's header + wrapped pills + 3-line bottom note squeeze `shortcuts-results` down to `137 px`, showing half a line and zero key chips.

## Root Cause

- `crates/strata-kit/src/slots/sidebar.rs:12,94-99`:
  ```rust
  pub const ICON_BOX: f32 = 16.0;
  pub fn rail_width(look: &Look) -> f32 {
      look.slots.sidebar.rail_width
          .unwrap_or(ICON_BOX + 2.0 * (ROW_INSET + look.space.xs))
  }
  ```
  Uses the fixed `ICON_BOX` constant instead of `look.icon_size.sm.max(ICON_BOX)`.
- `crates/strata-components/src/footer/reference/view.rs:224-245,323-336`: `compact_category_tab` fixes `.h(look.frame.control)` (causing wrapped pill labels to clip vertically at `text_size=48`), and the header + pills cap + wrapping bottom note leave almost no vertical space for `results` when text scales to `48 px`.

## Proposed Fix

- In `crates/strata-kit/src/slots/sidebar.rs:94-99`, compute default `rail_width` using `look.icon_size.sm.max(ICON_BOX)` (and scale the rail icon slot width accordingly) so rail icons never clip horizontally at large `text_size`.
- In `crates/strata-components/src/footer/reference/view.rs`:
  - Replace fixed `.h(look.frame.control)` on compact category pills with `.min_h(look.frame.control)` + vertical padding so pill text never slices vertically.
  - Cap the combined non-results chrome (or allow single-line horizontal scroll / tighter cap on the compact category strip and bottom note) so `shortcuts-results` always retains meaningful minimum height at `text_size=32`/`48`.
- Add layout tests at `text_size=48` verifying `rail_width >= look.icon_size.sm + 2 * ROW_INSET` and that `shortcuts-results` height comfortably displays at least one full shortcut row + key chip.

## Resolution

- **Sidebar rail width**: Already fixed on `strata-next` by `ffb7f4d72` (`QA2-DEV-03`), which replaced the fixed `ICON_BOX` constant in `strata_kit::slots::sidebar::rail_width` with `icon_box(look) + 2.0 * (ROW_INSET + look.space.xs)` (keeping `32 px` at default `text_size = 13` while scaling cleanly through `text_size = 32` and `48`). Extended the slot and sidebar rail tests to include `text_size = 32` alongside `8, 13, 25, 38, 48`.
- **F1 Shortcut Reference**: Updated `crates/strata-components/src/footer/reference/view.rs` so compact category pills use `.min_h(look.frame.control)` + vertical padding on a single horizontally scrollable row (`scroll_x`), added `on_focus_change` scroll-into-view for keyboard navigation across off-screen pills, and changed the bottom hint note to a single horizontally scrollable line (`scroll_x`) so `shortcuts-results` retains full space for section headings, shortcut rows, and key chips at `text_size = 32` and `48` without altering default `text_size = 13` layout.
- Added offscreen Rune tests in `crates/strata-components/src/footer/reference/tests.rs` verifying unclipped compact pills, single-line note, fully visible first shortcut row + keycap at `text_size = 13`, `32`, and `48` in `1200×760`, and keyboard roving/activation across off-screen compact category pills at `text_size = 48`.

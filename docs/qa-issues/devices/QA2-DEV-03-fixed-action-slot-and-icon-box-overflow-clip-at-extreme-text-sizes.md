---
id: QA2-DEV-03
title: "Fixed `ACTION_SLOT = 20px` and `ICON_BOX` cause Lock/Eject icons to collide at large text sizes (>=25 px), hit targets to overlap vertically at 8 px, and rail icons to clip in half"
status: fixed
severity: P1
area: devices
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [devices/volumes, devices/volumes/encrypted, devices/volumes/release, browser/sidebar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-DEV-03: Fixed `ACTION_SLOT = 20px` and `ICON_BOX` cause Lock/Eject icons to collide at large text sizes (>=25 px), hit targets to overlap vertically at 8 px, and rail icons to clip in half

## Summary

Sidebar device rows hardcode `ACTION_SLOT = 20.0` (for Lock/Eject buttons, busy spinner, and heading chevron) and `slot::ICON_BOX = 16.0` (which also defines `rail_width = 32 px`), while the glyphs inside them (`action_icon_size(look)`, `look.icon_size.md`) and `slot::row_height(look)` scale dynamically with `text_size`. At large text sizes (`>= 25 px`), Lock and Eject icons collide horizontally by 5+ px and rail icons slice in half inside the fixed 32 px rail; at small text sizes (`8 px`), 20×20 action buttons stick out above and below 15 px rows and overlap adjacent rows' buttons vertically by 3 px.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067` (`query: elements` rects):
    - **Large text (`ctrl+equal` ×12, `text_size ≈ 25`)**:
      - `sidebar-device-/dev/sdd1`: `[4.0, 440.0, 193.0, 46.0]`
      - `sidebar-device-/dev/sdd1-lock`: `[145.0, 453.0, 20.0, 20.0]`
      - `sidebar-device-/dev/sdd1-eject`: `[167.0, 453.0, 20.0, 20.0]`
      - Button center-to-center spacing is only `22.0 px` while `action_icon_size(look)` scales to `27×27 px` — Lock and Eject glyphs visibly overlap horizontally by 5 px.
    - **Very large text (`ctrl+equal` ×25, `text_size ≈ 38`, auto-rail)**:
      - `sidebar`: `[0.0, 78.0, 32.0, 604.0]` (fixed 32 px wide rail!)
      - `sidebar-device-/dev/sdd1`: `[4.0, 671.0, 24.0, 70.0]` (24 px wide inner slot while `look.icon_size.md` exceeds 32 px, clipping icons in half horizontally).
    - **Small text (`ctrl+minus` ×10, `text_size ≈ 8`)**:
      - `sidebar-device-/dev/sdd1`: `[4.0, 174.0, 193.0, 15.0]` (row height `15 px`, `y=174..189`)
      - `sidebar-device-/dev/sdd1-lock`: `[145.0, 171.5, 20.0, 20.0]` (`y=171.5..191.5`)
      - `sidebar-device-/dev/sdc1`: `[4.0, 191.0, 193.0, 15.0]` (`y=191..206`)
      - `sidebar-device-/dev/sdc1-lock`: `[145.0, 188.5, 20.0, 20.0]` (`y=188.5..208.5`)
      - Adjacent rows' `-lock` and `-eject` hit targets overlap vertically by **`3.0 px`** (`191.5 - 188.5 = 3.0 px`)!

## Reproduction Steps

1. Start a QA session with `--bus` and a fake `RemoteVolumeMonitor` providing adjacent encrypted removable volumes (`Unlocked Secret` on `/dev/sdd1` and `Vault One` on `/dev/sdc1`).
2. Scale text size up to ~25 px and inspect element rects:
   ```json
   {"key":"ctrl+equal","repeat":12}
   {"sleep":100}
   {"query":"elements"}
   ```
   Observe `-lock` and `-eject` remain `20×20` (`22 px` apart) while icons exceed `26 px`.
3. Scale text size up further (`{"key":"ctrl+equal","repeat":13}`) into auto-rail and observe `sidebar` remains `32 px` wide while row height is `70 px` and icons clip horizontally.
4. Reset (`{"key":"ctrl+0"}`) and shrink text size (`{"key":"ctrl+minus","repeat":10}`), then inspect `query: elements`: observe row height is `15 px` (`17 px` pitch) while `-lock`/`-eject` remain `20×20`, overlapping adjacent rows' buttons by `3.0 px`.

## Expected vs Actual

- **Expected**: `action_slot(look)`, `icon_box(look)`, and `rail_width(look)` scale proportionally with `look.icon_size` / `row_height(look)` (never exceeding `row_height(look)` at small text sizes, and expanding cleanly at large text sizes) so Lock/Eject icons never collide horizontally, rail icons are never clipped, and row action hit targets stay strictly inside their row bounds at all supported `text_size` values (`8..=38`).
- **Actual**: Fixed pixel constants `ACTION_SLOT = 20.0` and `ICON_BOX = 16.0` break layout, visual appearance, and pointer hit-testing at both ends of the `text_size` range.

## Root Cause

- `crates/strata-components/src/sidebar/rows.rs:16,18-20,23,74,464`: `ACTION_SLOT = 20.0` is a hardcoded constant used in `busy_slot` (`:74`), `device_actions` (`:464`), and `heading_body` (`crates/strata-components/src/sidebar/heading.rs:87`), whereas `action_icon_size(look)` (`rows.rs:18-20`) scales dynamically with `look.icon_size.{sm,md}`.
- `crates/strata-kit/src/slots/sidebar.rs:12,94-99`: `ICON_BOX = 16.0` is hardcoded, causing `row_shell` (`rows.rs:23,38`), `trash_icon` (`rows.rs:181,184`), and `rail_width(look)` (`ICON_BOX + 2.0 * (ROW_INSET + look.space.xs)`) to ignore `look.icon_size.md`.

## Proposed Fix

1. In `crates/strata-kit/src/slots/sidebar.rs`:
   - Replace hardcoded `ICON_BOX` usage with a Look-aware helper `pub fn icon_box(look: &Look) -> f32` (e.g., `look.icon_size.md.max(16.0).ceil()` clamped cleanly at tiny sizes, or `(look.icon_size.md).round()`).
   - Compute `rail_width(look)` from `icon_box(look) + 2.0 * (ROW_INSET + look.space.xs)` so the rail widens proportionally with icon size and never clips glyphs.
2. In `crates/strata-components/src/sidebar/rows.rs` and `heading.rs`:
   - Replace `const ACTION_SLOT: f32 = 20.0` with `fn action_slot(look: &Look) -> f32` sized to fit `action_icon_size(look)` plus padding (e.g., `(action_icon_size(look) + 4.0).min(slot::row_height(look))`) and clamp `action_icon_size(look)` to `<= (action_slot(look) - 2.0).max(8.0)` so icons never overflow their button box and action buttons never exceed `slot::row_height(look)` (eliminating vertical overlap at `text_size = 8`).
3. Add layout geometry tests in `crates/strata-components/src/sidebar/` at `text_size` 8, 13, 25, and 38 asserting:
   - `lock_rect.right() <= eject_rect.left()` (no horizontal collision)
   - `action_rect.top() >= row_rect.top() && action_rect.bottom() <= row_rect.bottom()` (no vertical overflow/overlap)
   - `rail_row.width() >= icon_size` (no horizontal clipping in rail mode).

## Resolution

- Added `strata_kit::slots::sidebar::icon_box(look)` scaled from `look.icon_size.md` and capped to `row_height(look)` (preserving `16.0` at default `text_size = 13`), and computed default `rail_width(look)` from `icon_box(look) + 2.0 * (ROW_INSET + look.space.xs)` (`32.0` at default `text_size = 13`).
- Replaced fixed `slot::ICON_BOX` sizing in `row_shell`, `row_icon`, `trash_icon`, and the sidebar update notice icon with `slot::icon_box(look)`.
- Replaced hardcoded `ACTION_SLOT = 20.0` in sidebar device action buttons, busy spinner slot, and section heading chevron slot with Look-aware `action_slot` / `action_slot_for` and `action_icon_size` / `action_icon_size_for` helpers capped to the row or heading height (`20.0` at default `text_size = 13`).
- Added unit and offscreen Rune layout/interaction tests across `text_size` 8, 13, 25, 38, and 48 in both full and rail modes.

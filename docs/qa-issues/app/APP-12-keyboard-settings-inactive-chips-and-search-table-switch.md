---
id: APP-12
title: "Settings → Keyboard: inactive chips lack strikethrough and Settings-wide search does not switch keymap tables"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/keyboard-shortcuts/remapping]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# APP-12: Settings → Keyboard: inactive chips lack strikethrough and Settings-wide search does not switch keymap tables

## Summary

Settings → Keyboard has two parity gaps compared to `main`: inactive keybind chips (such as `h`/`j`/`k`/`l` while type-to-search is enabled, or 10xer chord steps whose trigger is unbound) only dim their text color without applying strikethrough styling, and Settings-wide search indexes the entire Keyboard page as one coarse entry instead of matching individual actions and switching between Default and 10xer tables.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live in Settings → Keyboard (with type-to-search on): inactive `k`/`j`/`h`/`l` chips render muted without strikethrough (`button#settings-keymap-default-up-chip-1` description `"Doesn't work while a text field or menu has focus. k does nothing while type-to-search is on."`).
  - Source verified in `crates/strata-app/src/settings_dialog/keyboard/rows.rs:297-310` (`if chip.inactive { kit.c.text_muted } else { kit.c.text_base }`, no strikethrough) and `crates/strata-app/src/settings_dialog/search_index.rs:454-460` (single `KEYBOARD_SHORTCUTS` row; `keyboard.rs:138-144` never reads Settings-wide search or switches `keyboard.shown`).

## Reproduction Steps

1. Open Settings (`Ctrl+,`) → **Keyboard** in Default mode with type-to-search enabled.
2. Inspect the `k`, `j`, `h`, `l` keybind chips next to `Move up` / `Move down` / `Move left` / `Move right`.
3. Observe they are dimmed (`text_muted`) with no strikethrough line.
4. Type `"Sort chord"` in the Settings-wide search field while `Default` is shown; observe that Settings-wide search does not match individual shortcuts or switch the Keyboard page to the `10xer mode` table.

## Expected vs Actual

- **Expected** (`main` `src/ui/settings/keyboard.rs`, `lgse/strata#1885`):
  1. Inactive keybind chips render with strikethrough styling in addition to muted ink.
  2. Settings-wide search matches individual action names and localized key labels, automatically switching the Keyboard page between Default and 10xer tables when matches exist only in the other table (see also `SET-10`).
- **Actual**:
  1. `keyboard/rows.rs:297-310` only changes text color to `kit.c.text_muted`.
  2. `search_index.rs:454-460` indexes only one coarse `"Keyboard shortcuts"` row and never switches `keyboard.shown`.

## Root Cause

- `crates/strata-app/src/settings_dialog/keyboard/rows.rs:297-310`: `key_chip` applies no strikethrough text style or strike line when `chip.inactive` is true.
- `crates/strata-app/src/settings_dialog/search_index.rs:454-460` and `crates/strata-app/src/settings_dialog/keyboard.rs:136-148`: per-shortcut indexing and cross-table auto-switching were not ported (shared with `SET-10`).

## Proposed Fix

- Apply strikethrough styling (or draw a centered 1 px strike line over the chip text) when `chip.inactive` is true in `crates/strata-app/src/settings_dialog/keyboard/rows.rs:297-310`.
- Coordinate with `SET-10` to index per-shortcut action names and localized key labels in Settings-wide search, and update `settings_dialog/keyboard.rs` so Settings-wide queries filter rows and switch `keyboard.shown` when matches exist only in the other keymap table.
- Add unit tests covering inactive-chip strikethrough rendering and cross-table Settings-wide search switching.

## Resolution

- Updated `crates/strata-app/src/settings_dialog/keyboard/rows.rs` so inactive keybind chips render with strikethrough (`El::strike`), muted ink (`kit.c.text_muted`), transparent background, and a dashed border (`El::border_dash`).
- Resolved together with `SET-10` by indexing per-command shortcuts in Settings-wide search and adding `keyboard::follow_search` to switch `keyboard.shown` between Default and 10xer tables when Settings-wide search matches only the hidden table.
- Added offscreen tests in `crates/strata-app/src/settings_dialog/keyboard/tests.rs` verifying inactive-chip strikethrough rendering (type-to-search shadowed keys and unreachable 10xer chord steps) and cross-table Settings-wide search switching.

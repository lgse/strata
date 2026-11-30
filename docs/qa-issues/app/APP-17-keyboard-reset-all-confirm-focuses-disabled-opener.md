---
id: APP-17
title: 'Confirming Settings → Keyboard → "Reset all" focuses the now-disabled button, jumping focus out of the page'
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/dialogs, app/keyboard-shortcuts/remapping]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# APP-17: Confirming Settings → Keyboard → "Reset all" focuses the now-disabled button, jumping focus out of the page

## Summary

When confirming Settings → Keyboard → **Reset all** → **Reset**, resetting all keybind overrides disables the **Reset all** button, yet `reset_all::confirm` unconditionally calls `dismiss(app, tx)` which requests `tx.focus(RESET_ALL_KEY, true)`. Because `RESET_ALL_KEY` is now disabled, focus falls out of the Keyboard page onto the Settings navigation rail (e.g., `General` or `About`) instead of landing on the enclosing `Default` / `10xer mode` switcher.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`): in Settings → `Keyboard settings`, removing `k` from `Move up`, clicking `Reset all`, and clicking `Reset` leaves focus on `button#settings-nav-general` (`focus: button role="button" name="General"` — completely outside the Keyboard page; previously observed jumping to `About` depending on rail state).
  - Source verified in `crates/strata-app/src/settings_dialog/keyboard/reset_all.rs:25-36` (`confirm` calls `dismiss`, which calls `tx.focus(RESET_ALL_KEY, true)`) and `crates/strata-app/src/settings_dialog/keyboard.rs:236-246` (`.disabled(!overridden)`).
  - Confirmed not a Rune bug: Rune fixed disabled-opener `focus_return` in `anomalyco/rune#559` / PR `#1492`; here Strata explicitly overrides focus with `tx.focus(RESET_ALL_KEY, true)`.

## Reproduction Steps

1. Open Settings (`Ctrl+,`) → **Keyboard settings**.
2. Remove any shortcut chip (e.g., click `Remove k from “Move up”`) so **Reset all** becomes enabled.
3. Click **Reset all** (`button#settings-keymap-reset-all`) to open `"Reset all keybinds?"`.
4. Click **Reset** (`button#settings-keymap-reset-all-confirm`).
5. Query focus (`{"query":"tree"}`) and observe focus jumped to the Settings sidebar (`General`) instead of the `Default` / `10xer mode` switcher (`settings-keymap-maps-0`).

## Expected vs Actual

- **Expected** (`main` `src/ui/modal/focus.rs`, `lgse/strata#2030`): Confirming `"Reset all keybinds?"` disables the **Reset all** button and moves focus to the enclosing mode switcher (`Default` / `10xer mode` segment in `MAPS_KEY`), while cancelling with `Cancel`/`Escape` returns focus to the still-enabled **Reset all** button.
- **Actual**: `reset_all::confirm` calls `dismiss`, which unconditionally runs `tx.focus(RESET_ALL_KEY, true)` on the disabled button, causing Rune to fall back outside the Keyboard page onto the Settings nav rail.

## Root Cause

- `crates/strata-app/src/settings_dialog/keyboard/reset_all.rs:25-36`:
  ```rust
  pub(in crate::settings_dialog) fn dismiss(app: &mut App, tx: &mut Tx) {
      if app.settings_dialog.keyboard.confirm.take().is_some() {
          tx.focus(RESET_ALL_KEY, true);
      }
  }

  fn confirm(app: &mut App, tx: &mut Tx) {
      if let Some(map) = app.settings_dialog.keyboard.confirm {
          shell::saved(app).change(|s| s.keymap.reset_map(map));
      }
      dismiss(app, tx);
  }
  ```
- `crates/strata-app/src/settings_dialog/keyboard.rs:239` immediately renders `RESET_ALL_KEY` with `.disabled(!overridden)` (now `true`), invalidating the requested focus target.

## Proposed Fix

- In `crates/strata-app/src/settings_dialog/keyboard/reset_all.rs:31-36`, have `confirm` clear `keyboard.confirm`, reset the map, and focus the active mode segment of `MAPS_KEY` (e.g., `format!("{MAPS_KEY}-{}", index)` for `Map::Default`/`Map::Tenxer`), keeping `tx.focus(RESET_ALL_KEY, true)` only for Cancel/Escape dismissal.
- Add a unit test in `crates/strata-app/src/settings_dialog/keyboard/tests.rs` asserting focus lands on the active `MAPS_KEY` segment after confirming Reset all, and returns to `RESET_ALL_KEY` after cancelling.

## Resolution

- Wired `reset_all::confirm` through `StrataDialog::primary_tx` so confirming **Reset** resets the active keymap, updates live/preview bindings, and explicitly focuses the active mode switcher segment (`map_segment_key(map)`, i.e. `settings-keymap-maps-0` for `Map::Default` and `settings-keymap-maps-1` for `Map::Tenxer`) while preserving focus-ring modality (`tx.focus_visible() || tx.by_keys()`). Because the explicit focus target lies outside the closing stacked dialog and remains enabled, Rune keeps it instead of running `return_focus(RESET_ALL_KEY)`.
- Kept `.return_focus(RESET_ALL_KEY)` on the dialog so cancelling via **Cancel**, `Escape`, close, or backdrop click still returns focus to the enabled **Reset all** button.
- Added offscreen regression coverage in `crates/strata-app/src/settings_dialog/keyboard/tests.rs` for both `Map::Default` and `Map::Tenxer` across Cancel, `Escape`, click-Reset, `Enter`-Reset, and subsequent frames.

---
id: APP-16
title: "Modal dialogs lack Up/Down arrow focus navigation, Down-to-open menus, and tab-strip arrow keys"
status: blocked-upstream
severity: P2
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/dialogs, browser/selection/keyboard-navigation]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: ["anomalyco/rune#2851"]
consolidated_ids: ["BRW-SEL-21"]
---

# APP-16: Modal dialogs lack Up/Down arrow focus navigation, Down-to-open menus, and tab-strip arrow keys

## Summary

Modal dialogs on `strata-next` only route `Left`/`Right` between footer buttons: pressing `Up` or `Down` outside a text field does nothing, pressing `Down` on a focused menu button does not open its menu, and tabbed dialogs (such as the Custom Action Editor) lack tab-strip arrow navigation. General 2D geometric arrow focus navigation also requires upstream Rune support (`anomalyco/rune#2851`).

*(Consolidates `BRW-SEL-21`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`): opening `Permanently delete 1 item?` (`Shift+Delete`) and pressing `Up` or `Down` leaves focus unchanged on `button#delete-confirm-1-primary` (`Left`/`Right` move between `Cancel` and `Permanently delete 1 item`).
  - Source verified in `crates/strata-components/src/dialog/keys.rs:20-52` (`Key::Up`/`Key::Down` return `Route::Pass`) and `crates/strata-app/src/settings_dialog/message.rs:185-198` (`inline_message` ignores all arrow keys).
  - Upstream Rune `anomalyco/rune#2851` confirmed headless: `focus_group()` collapses Tab stops to one and walks 1D tree order rather than 2D layout geometry, and `Tx::read_elements` is asynchronous after `on_key`.

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"select":{"entry":"todo.txt"}}
   {"key":"shift+Delete"}
   {"key":"Up"}
   {"query":"tree"}
   {"key":"Down"}
   {"query":"tree"}
   ```
2. Observe focus stays pinned on `Permanently delete 1 item` on both `Up` and `Down`.
3. Open Settings → Keyboard → `Reset all` (inline message dialog) and press `Left`/`Right`/`Up`/`Down`; observe no arrow navigation at all.
4. Open Settings → Actions → `New action…` and test `Up`/`Down` between form rows, `Down` on dropdown/menu buttons, and `Left`/`Right` on the editor tab strip.

## Expected vs Actual

- **Expected** (`main` `src/ui/modal/focus.rs`, `focus_navigation.rs`, `lgse/strata#175`, `#1739`): With focus outside a text field in a modal dialog, unmodified `Up`/`Down`/`Left`/`Right` move focus geometrically to the nearest focusable control in that direction, `Down` on a focused menu button opens its menu, and tabbed dialogs support arrow keys on their tab strip while `Tab`/`Shift+Tab` still visit all controls normally.
- **Actual**: `DialogShell` only handles `Left`/`Right` on the footer button slice; `Up`/`Down` do nothing; `inline_message` ignores all arrow keys; menu buttons do not open on `Down`; tabbed dialog strips lack arrow navigation.

## Root Cause

- **Strata**:
  - `crates/strata-components/src/dialog/keys.rs:20-52` routes only `Key::Left` and `Key::Right` across `footer: &[String]`.
  - `crates/strata-app/src/settings_dialog/message.rs:185-198` handles only `Escape`, `Enter`, and `Tab`/`Shift+Tab`.
  - Menu buttons and dialog tab strips do not bind `Down`-to-open / horizontal tab-strip arrows.
- **Upstream Rune (`anomalyco/rune#2851`)**: Rune lacks opt-in 2D geometric directional focus navigation (`crates/rune/src/runtime/input/focus.rs:906-918,1040-1086`), and `Tx::read_elements` is deferred so Strata cannot synchronously resolve 2D geometry inside `on_key`.

## Proposed Fix

- **Immediate Strata-side fixes**:
  - Add `Left`/`Right` footer arrow routing to `settings_dialog/message.rs:185-198` (`inline_message`).
  - Wire `Down` on focused dialog menu buttons to open their menu, and add `Left`/`Right` roving focus to tabbed-dialog tab strips (e.g., Custom Action Editor).
- **Full 2D dialog navigation (depends on `anomalyco/rune#2851`)**: Adopt Rune's opt-in 2D directional focus container in `DialogShell` once `#2851` lands, preserving `Tab`/`Shift+Tab` across all controls and letting text fields/sliders claim arrows first.
- Add unit tests covering `inline_message` arrows, `Down`-to-open menus, tab-strip arrows, and 2D dialog arrow navigation.

## Resolution

All Strata-side improvements have landed while general 2D geometric directional focus navigation remains blocked upstream on `anomalyco/rune#2851` (confirmed still unfixed on Rune `81d3d067` in `crates/rune/src/runtime/input/focus.rs`, where `focus_group()` remains 1D tree order with a single collapsed Tab stop):

- **Confirmation overlays (`inline_message`)**: Settings confirmation and save-notice overlays (`Reset all`, `Delete this theme?`, `Delete this action?`, save notice) were migrated from `settings_dialog/message.rs` to stacked `StrataDialog`s (inheriting `DialogShell`'s unmodified `Left`/`Right` footer arrow routing), now locked down by regression tests.
- **`Down`-to-open on focused dialog menu/dropdown/popover triggers**: Added unmodified `Key::Down` opening (ignoring modifiers, consuming key repeats while closed, and staying out of the way when already open) on Settings `choice_menu` dropdowns, Interface font picker, Updates release picker, compact Settings search popover, Custom Action Editor `Library` and `More icons` popovers (also fixing `Down`/`Enter` from the Script Library search field), `IconPicker::button` (Customize), and `ColorPicker::button` (Theme Editor).
- **Dialog tab-strip, navigation-rail, and segmented-bar arrows**: Verified `Left`/`Right`/`Home`/`End` tab switching and `Tab`/`Shift+Tab` traversal on `TabbedForm` (both `Mounting::Kept` and `Mounting::Rebuilt`, including Custom Action Editor), and added unmodified arrow focus navigation to the Settings navigation rail (`Up`/`Down`/`Home`/`End`) and horizontal segmented toggle bars in Settings, Custom Action Editor, Compress, and Format Drive without altering `Tab`/`Shift+Tab` order.
- **Remaining blocker**: Full 2D geometric `Up`/`Down`/`Left`/`Right` focus traversal across arbitrary controls inside `DialogShell` awaits `anomalyco/rune#2851`.

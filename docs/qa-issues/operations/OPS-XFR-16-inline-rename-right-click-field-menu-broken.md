---
id: OPS-XFR-16
title: "Right-clicking inside the inline rename text field is broken (FieldMenu dropped and no blur hold)"
status: fixed
severity: P2
area: operations
source_pass: pass1
category: "Rune Bug"
feature_nodes: [operations/rename]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# OPS-XFR-16: Right-clicking inside the inline rename text field is broken (`FieldMenu` dropped and no blur hold)

## Summary

Right-clicking inside an active inline rename text field (`F2`) does nothing: no Cut/Copy/Paste/Select All context menu opens. `RenameEditor` intercepts secondary presses and emits `RenameIntent::FieldMenu` (preventing Rune's `App::on_field_menu` flow), `strata-app` explicitly drops `RenameIntent::FieldMenu`, and `rename::tick` never holds blur while `menus::field_menu_open` is active.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Reproduced live in `ver-ops-xfr` on repinned Rune `81d3d067` (confirming Rune `r520`'s `TextInput::plain` focus fix did not affect this Strata-side bug): selecting `notes.txt`, pressing `F2`, and sending `{"click":{"field":true},"button":3}` leaves `"field":{"caret":5,"focused":true,"name":"Rename","selection":[0,5],"text":"notes.txt"}` and `"menu":null`.
  - Verified in `crates/strata-components/src/rename/editor.rs:173, 208-217`, `crates/strata-components/src/rename/state.rs:192-224`, `crates/strata-app/src/rename.rs:397-400, 421-430`, and `crates/strata-app/src/menus/field.rs:37-79`.
  - *Related upstream Rune inline-rename issue*: `anomalyco/rune#2843` separately tracks `Escape` cancelling a pending dead key leaking into inline rename (`tests/qa/scenarios/inline_renaming/tone-mark-escape-before-rename.jsonl`); `OPS-XFR-16` itself is purely Strata-side and not blocked on `#2843`.

## Reproduction Steps

1. Start Strata in any directory containing `notes.txt`.
2. Open inline rename and right-click the active rename field:
   ```json
   {"select":{"entry":"notes.txt"}}
   {"key":"F2"}
   {"wait":{"field":{"focused":true}},"message":"rename opened"}
   {"click":{"field":true},"button":3}
   {"sleep":150}
   {"query":"state"}
   ```
3. Observe `"menu": null` — no edit context menu opens.

## Expected vs Actual

- **Expected**: Right-clicking inside the inline rename text field opens the localized Cut/Copy/Paste/Select All field context menu (matching `main`'s `gtk::Entry` context menu and Rune's Location Bar / Custom Action / Settings fields), keeps the inline rename open while the menu holds focus, and restores focus to the rename field after an action or dismissal.
- **Actual**: Secondary presses inside `text-input#rename-field` are swallowed by `RenameEditor`'s `on_secondary_press` handler and discarded by `rename::heard`, so no menu opens; additionally, `rename::tick` has no blur-hold for `menus::field_menu_open(app, tx)`.

## Root Cause

- `crates/strata-components/src/rename/editor.rs:173, 208-217` attaches `.on_secondary_press(menu_press(cfg))` onto the `text_input`, consuming the secondary press and emitting `RenameIntent::FieldMenu` before Rune's native `App::on_field_menu` → `menus::field::open` (`crates/strata-app/src/menus/field.rs:43-52`) can run.
- `crates/strata-app/src/rename.rs:397-400` explicitly discards `RenameIntent::FieldMenu`:
  ```rust
  if matches!(intent, RenameIntent::FieldMenu { .. }) {
      return;
  }
  ```
- `crates/strata-app/src/rename.rs:421-430` (`tick`) never checks `menus::field_menu_open(app, tx)` and never calls `RenameState::menu_opened()` / `menu_closed()` (`crates/strata-components/src/rename/state.rs:208-224`), so if `menus::field::open` focuses `"field-menu-menu"`, `RenameState::tick` (`state.rs:198-201`) immediately commits/closes the editor via `By::Blur`.

## Proposed Fix

- Follow the pattern used by `location/mod.rs:195`, `customize/custom.rs:92`, and `settings_dialog/mod.rs:587`:
  1. Remove the intercepting `.on_secondary_press(menu_press(cfg))` from `RenameEditor` (or make it opt-in for non-`App::on_field_menu` hosts like `strata-gallery`) so secondary clicks reach Rune's `App::on_field_menu` → `menus::field::open`.
  2. Guard blur commit in `rename::tick` (calling `app.rename.state.menu_opened()` / `menu_closed()` or passing a `field_menu_open` flag) whenever `menus::field_menu_open(app, tx)` is true, ensuring focus returns to the rename field when the menu resolves or dismisses.
- Add a headless test in `crates/strata-app/src/menus/tests.rs` (mirroring `right_clicking_the_location_bar_keeps_editing_open_and_resolves_actions`) verifying right-clicking the inline rename field opens Cut/Copy/Paste/Select All without blur-committing and applies Paste/Select All cleanly.

## Resolution

- Added `RenameEditor::field_menu(bool)` (default `true` for gallery/component callers) so `strata-app`'s inline rename editor disables `RenameEditor`'s intercepting `on_secondary_press`, letting secondary clicks and the Context Menu key reach Rune's `App::on_field_menu` → `menus::field::open` without opening the file-row context menu.
- Added `RenameState::hold(bool)` and wired `rename::tick` to hold blur commits while `menus::field_menu_open(app, tx)` is active, keeping inline rename open across menu actions and dismissals while preserving genuine blur commits.
- Added behavioral tests in `crates/strata-components/src/rename/tests.rs` and `crates/strata-app/src/menus/tests/rename_field.rs` covering Columns, List, and Icons views.

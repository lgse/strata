---
id: QA2-SET-06
title: "Selecting another theme card while Custom Theme Editor is open leaves the editor open with stale swatches (and duplicate `\"Add theme\"` button names)"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-06: Selecting another theme card while Custom Theme Editor is open leaves the editor open with stale swatches (and duplicate `"Add theme"` button names)

## Summary

When the inline `Add a theme` (or `Edit theme`) editor is open and the user clicks a different theme card in the Theme Library, Strata switches live to the clicked theme and clears preview tracking, but leaves the editor open below with stale swatches from the previous theme. In addition, while `Add a theme` is open, the library footer keeps `button#settings-theme-add` (`name="Add theme"`) enabled alongside the editor's submit button `button#settings-theme-editor-save` (`name="Add theme"`), creating two identical `"Add theme"` buttons on the page.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree after opening `Add theme` (on `Azure Glow`) and then clicking `Catppuccin Latte`:
    ```text
    button#settings-theme-add role="button" name="Add theme" (1030,276 94x24)
    group#settings-theme-editor role="panel" (312,310 816x372)
      button#settings-theme-color-background-button role="button" name="Background" description="#03111e" (330,400 54x24)
    button#settings-theme-editor-save role="button" name="Add theme" (1016,640 94x24)
    ```
    The app switched to light `Catppuccin Latte`, yet the dark `#03111e` editor stayed open with two simultaneously enabled `"Add theme"` buttons.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Appearance settings"}}
   {"click":{"role":"button","name":"Add theme"}}
   {"click":{"role":"toggle button","name":"Light"}}
   {"click":{"role":"text","name":"Search themes"}}
   {"type":"Catppuccin Latte"}
   {"click":{"role":"toggle button","name":"Catppuccin Latte"}}
   {"query":"tree"}
   ```
2. Observe `group#settings-theme-editor` remains open with dark `Azure Glow` swatches (`#03111e`) and both `settings-theme-add` and `settings-theme-editor-save` carry accessible name `"Add theme"`.

## Expected vs Actual

- **Expected**: Selecting another theme card in the Theme Library cleanly closes the inline theme editor (dismissing its draft/preview), and while the create editor is open the footer `"Add theme"` trigger is hidden or disabled (or given a distinct action/state) so there are never two identical `"Add theme"` buttons.
- **Actual**: Selecting a theme card only clears preview tracking while leaving the editor open with stale colors from the prior theme, and both `"Add theme"` buttons stay active simultaneously.

## Root Cause

- `crates/strata-app/src/settings_dialog/appearance_page.rs:597-609` (`select_theme_id`): calls `app.settings_dialog.theme_editor.clear_preview_tracking()` and `shell::saved(app).clear_theme_preview()`, but never calls `theme_editor::dismiss(app, tx)` to close the open editor.
- `crates/strata-app/src/settings_dialog/theme_editor/view.rs:32-56` (`build_footer_and_editor`, `library_footer`): always renders an enabled `Button::new(tr("Add theme"))` (`ADD_THEME_KEY`) even when `theme_editor.is_open()` is `true` and `editor_actions` also renders `Button::new(tr("Add theme"))` (`SAVE_KEY`).

## Proposed Fix

1. In `select_theme_id()` (`crates/strata-app/src/settings_dialog/appearance_page.rs:597-609`), call `theme_editor::dismiss(app, tx)` whenever `app.settings_dialog.theme_editor.is_open()` so switching themes closes the editor cleanly.
2. In `library_footer()` (`crates/strata-app/src/settings_dialog/theme_editor/view.rs:44-56`), disable or hide `ADD_THEME_KEY` while the Create editor is already open (or label the submit button `"Save theme"` / `"Create theme"` to eliminate the duplicate accessible name).
3. Add a unit/offscreen test verifying that clicking a theme card closes an open editor and that no duplicate `"Add theme"` button names coexist.

## Resolution

- Added `theme_editor::discard_for_switch(app)` and invoked it in `select_theme_id`, `follow_system_row`, and `follow_omarchy_rows` before clearing preview state and applying the newly chosen theme/mode, so selecting another theme card or switching theme modes cleanly closes any open Create or Edit editor without flashing or reverting the selection.
- Updated `library_footer()` in `crates/strata-app/src/settings_dialog/theme_editor/view.rs` to hide the footer `settings-theme-add` trigger while the Create editor is open (and routed delete-dialog return focus to the name field when Create mode is open), ensuring only one `"Add theme"` button exists in the accessibility tree at a time.
- Added offscreen regression coverage in `crates/strata-app/src/settings_dialog/theme_editor/tests.rs` verifying both Create/Edit dismissal on theme card click, mode-switch dismissal, and unique `"Add theme"` button naming.

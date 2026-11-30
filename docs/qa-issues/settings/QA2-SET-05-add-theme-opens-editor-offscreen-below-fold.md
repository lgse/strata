---
id: QA2-SET-05
title: "Clicking `Add theme` opens the Custom Theme Editor off-screen below the fold without scrolling it into view"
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

# QA2-SET-05: Clicking `Add theme` opens the Custom Theme Editor off-screen below the fold without scrolling it into view

## Summary

On a default 1200×760 window, clicking `Add theme` on Settings → Appearance mounts the inline `Add a theme` editor panel below the bottom edge of `scroll-view#settings-page` and focuses the off-screen `Theme name` input without scrolling the page. Users see only the top sliver of `"Add a theme"` sliced off at the bottom of the dialog and must manually scroll down to see the editor they just opened.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree immediately after clicking `Add theme`:
    ```text
    focus: text-input role="text" name="Theme name"
    scroll-view#settings-page role="scroll pane" (264,76 912x660)   # viewport bottom y = 736
    button#settings-theme-add role="button" name="Add theme" (1030,672 94x24)
    group#settings-theme-editor role="panel" (312,706 816x372)     # spans y = 706..1078
    text-input#input role="text" name="Theme name" text="" [focused] (338,762 764x16)  # below y = 736
    button#settings-theme-editor-save role="button" name="Add theme" (1016,1036 94x24)
    ```

## Reproduction Steps

1. Launch Strata at default `1200×760` via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Appearance settings"}}
   {"click":{"role":"button","name":"Add theme"}}
   {"query":"tree"}
   ```
2. Compare `scroll-view#settings-page` bottom (`y = 736`) against `group#settings-theme-editor` (`y = 706..1078`) and focused `Theme name` (`y = 762`) — the editor and its focused input are off-screen below the viewport.

## Expected vs Actual

- **Expected**: Clicking `Add theme` (or `Edit` on a custom theme row) scrolls `scroll-view#settings-page` so the newly mounted `group#settings-theme-editor` panel (header, name field, swatches, and action buttons) is immediately visible inside the viewport.
- **Actual**: `open_create` and `open_edit` set `state.open = true` and call `tx.focus_when_shown(NAME_KEY, ...)` without scrolling `settings-page` to reveal `settings-theme-editor`.

## Root Cause

- `crates/strata-app/src/settings_dialog/theme_editor/mod.rs:350-352` (`open_create`) and `368-370` (`open_edit`): open the inline editor and schedule focus on `NAME_KEY`, but never call `tx.scroll_into_view(...)` (or `tx.scroll_to(...)` on `controls::PAGE_SCROLL`) to bring `EDITOR_PANEL_KEY` into the `settings-page` scroll viewport.
- `crates/strata-app/src/settings_dialog/theme_editor/view.rs:32-42`: appends `editor_panel(...)` below `library_footer(...)`, which at default 1200×760 sits right at `y = 672` (30 px above the bottom of `settings-page`).

## Proposed Fix

1. In `open_create` and `open_edit` (`crates/strata-app/src/settings_dialog/theme_editor/mod.rs:340-370`), request scrolling `EDITOR_PANEL_KEY` (or `SAVE_KEY`/`NAME_KEY`) into view on `controls::PAGE_SCROLL` once mounted (e.g., via Rune's `scroll_into_view` / pending scroll on next frame in `theme_editor::poll`).
2. Add an offscreen test clicking `Add theme` at `1200×760` and asserting that `Theme name` and the `Add a theme` panel lie within `scroll-view#settings-page`'s visible vertical bounds.

## Resolution

- Added `focus_and_reveal_editor(tx)` in `crates/strata-app/src/settings_dialog/theme_editor/mod.rs` and called it from both `open_create` and `open_edit` so opening the inline editor issues one-shot `tx.scroll_into_view_in(PAGE_SCROLL, ...)` requests for `EDITOR_PANEL_KEY`, `EDITOR_HEADING_KEY`, and `NAME_KEY` in the same frame the panel mounts.
- Keyed the editor heading (`settings-theme-editor-heading`) with top padding in `crates/strata-app/src/settings_dialog/theme_editor/view.rs` so viewports shorter than the editor panel still keep the heading and focused `Theme name` field inside the top of `settings-page` rather than scrolling them past the top edge.
- Added offscreen regression test `settings_dialog::theme_editor::tests::opening_theme_editor_scrolls_into_view_for_create_edit_short_viewport_and_keeps_user_scroll` covering `Add theme` at `1200×760`, `Edit` on a custom theme row, short-viewport bounds (`1200×380`), and preserving subsequent user wheel scrolling.

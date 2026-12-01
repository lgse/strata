---
id: BRW-NAV-22
title: "`Ctrl+Shift+K` (`jump-folder`) omits `.when(outside_menu)` at `Stage::AfterYield` and fires over open context menus"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/navigation/folder-jump]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-22: `Ctrl+Shift+K` (`jump-folder`) omits `.when(outside_menu)` at `Stage::AfterYield` and fires over open context menus

## Summary

Pressing `Ctrl+Shift+K` while a file or sidebar context menu is open immediately opens the `"Jump to a folder…"` palette instead of being blocked by the open menu. Unlike `search` (`Ctrl+K`), which guards its `Stage::AfterYield` entry with `.when(outside_menu)`, `jump-folder` omits that guard.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-brw-nav` run on Rune `81d3d067`: right-clicked `report.md` (opening the 19-item file context menu), then sent `{"key":"ctrl+shift+k"}`. Result: `{"dialog":"Jump to a folder…","menu":null,"field":{"caret":0,"focused":true,"name":"Jump to a folder…","selection":null,"text":""}}`.
  - Source check: `crates/strata-app/src/palette/mod.rs:104` guards `search`'s `Stage::AfterYield` with `.when(outside_menu)`, whereas `jump-folder` at `palette/mod.rs:119-123` omits `.when(outside_menu)`, and `toggle_jump` (`palette/mod.rs:176-183`) checks only `app.palette.menu.is_open()`.

## Reproduction Steps

1. Start a live QA session and right-click any entry to open its context menu:
   ```bash
   "$QA" ver-brw-nav send '{"click":{"entry":"report.md"},"button":3}'
   ```
2. Press `Ctrl+Shift+K` while the context menu is open:
   ```bash
   "$QA" ver-brw-nav send '{"key":"ctrl+shift+k"}' | jq '{dialog: .app.dialog, menu: .app.menu}'
   ```

## Expected vs Actual

- **Expected**: Pressing `Ctrl+Shift+K` while a file, folder, or sidebar context menu is open does not open `"Jump to a folder…"` (matching `Ctrl+K` and `main`'s GTK popover key grab in `src/ui/window/keyboard.rs:54-60`).
- **Actual**: `"Jump to a folder…"` opens immediately while the context menu is active.

## Root Cause

- `strata-next`: `crates/strata-app/src/palette/mod.rs:119-123` registers `JUMP_TO_FOLDER` at `Stage::AfterYield` without `.when(outside_menu)`, and `crates/strata-app/src/commands/owners.rs:161-165` allows `Stage::AfterYield` to run under `Holds::Menu`.
- `main` reference: `src/ui/window/keyboard.rs:54-60`.

## Proposed Fix

1. Add `.when(outside_menu)` to `jump-folder`'s `Stage::AfterYield` key entry in `crates/strata-app/src/palette/mod.rs:119-123` (matching `search` at line `104`).
2. Note: coordinate with `QA2-APP-01` (which also requires guarding `Stage::AfterYield` against active text fields like the Location Bar).
3. Add a unit test in `crates/strata-app/src/palette/tests.rs` opening a file context menu and asserting `Ctrl+Shift+K` does not open the folder-jump palette.

## Resolution

- Added `.when(outside_menu)` to `jump-folder`'s `Stage::AfterYield` key registration in `crates/strata-app/src/palette/mod.rs` (matching `search`), preventing `Ctrl+Shift+K` from opening `"Jump to a folder…"` while any context menu holds `Holds::Menu`, while keeping normal open/toggle and `Ctrl+L` Location Bar hand-off intact.
- Added behavioral regression test `palette::tests::ctrl_shift_k_is_blocked_over_open_context_menus_and_opens_after_close` in `crates/strata-app/src/palette/tests.rs` covering file, folder, and sidebar context menus as well as opening and toggling `"Jump to a folder…"` once menus close.

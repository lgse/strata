---
id: REM-13
title: "OpenMenu::refresh unconditionally closes and reopens submenus, resetting submenu scroll offsets"
status: fixed
severity: P3
area: remote
source_pass: pass1
category: "Rune Bug"
feature_nodes: [remote/file-providers/external]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-13: OpenMenu::refresh unconditionally closes and reopens submenus, resetting submenu scroll offsets

## Summary

Whenever an asynchronous external file provider menu reply or `invalidate` refresh arrives while a context menu is open, `OpenMenu::refresh` unconditionally calls `state.close_submenu(0)` followed by `state.open_submenu(&reopened)`. That tears down and recreates all submenu scroll `Bar` handles even when the open submenu branch still exists, snapping any scrolled open submenu—including non-provider submenus such as `Open With…`—back to scroll offset `0.0`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - Verified directly in `crates/strata-app/src/file_providers/menus.rs:55-80` and `crates/strata-components/src/context_menu/state.rs:130-137,173-200` at `8c235cb5c`.

## Reproduction Steps

1. Install an external file provider whose `menu` response arrives asynchronously (e.g., ~100–300 ms delay or triggered by an `invalidate` event while the menu is open).
2. Right-click a file to open the context menu, immediately open a scrollable submenu (e.g., a tall `Open With…` list or a tall provider submenu), and scroll it down past offset `0.0`.
3. Wait for the provider's asynchronous `menu` reply / `invalidate` refresh to land and call `OpenMenu::refresh`.
4. Observe the open submenu's scroll offset.

## Expected vs Actual

- **Expected**: Matching `main`, updating provider sections in an open context menu preserves open submenus and their scroll positions when the open submenu branch still exists in the updated model.
- **Actual**: `state.close_submenu(0)` drains and releases all submenu `scroll_bars` (`open.drain_bars_past(0)`), and `state.open_submenu(&reopened)` allocates fresh bars starting at scroll offset `0.0`, snapping the user back to the top.

## Root Cause

- `crates/strata-app/src/file_providers/menus.rs:70-79`:
  ```rust
  let open_branches = open_branch_ids(&model, state.submenu());
  self.sections = sections.clone();
  splice_provider_sections(&mut model, provider_slot, sections);
  let reopened = resolve_branch_ids(&model, &open_branches);
  state.update_model(model);
  state.close_submenu(0);
  if !reopened.is_empty() {
      state.open_submenu(&reopened);
  }
  ```
- `crates/strata-components/src/context_menu/state.rs:130-137`: `ContextMenuState::update_model` **already** remaps `open.submenu` across section shifts via `remap_submenu_path(&open.model.sections, &model.sections, &open.submenu)` and only drains bars past `remapped.len()`, preserving scroll bars for surviving submenus.
- `crates/strata-components/src/context_menu/state.rs:191-200`: Immediately calling `state.close_submenu(0)` after `update_model` unnecessarily truncates `open.submenu` to `0` and calls `open.drain_bars_past(0)`, destroying the preserved `Bar` instances.
- **Main reference**: `src/ui/file_providers/menus.rs:524-544`.

## Proposed Fix

1. In `crates/strata-app/src/file_providers/menus.rs:70-79`, let `state.update_model(model)` handle submenu path remapping directly (or only adjust submenu state when `state.submenu() != reopened.as_slice()`, never calling `close_submenu(0)` when the branch path matches).
2. Verify `remap_submenu_path` in `crates/strata-components/src/context_menu/state.rs` matches by `item.action` (equivalent to `open_branch_ids` / `resolve_branch_ids`) so provider section insertions before a submenu keep the submenu index accurate without dropping its `Bar`.
3. Add a unit test in `crates/strata-app/src/file_providers/tests.rs` verifying that `OpenMenu::refresh` preserves open submenu state and scroll bar handles when the open branch still exists after provider sections arrive or change.

## Resolution

- `OpenMenu::refresh_with_send_to` (`crates/strata-app/src/file_providers/menus.rs`) delegates submenu path remapping directly to `ContextMenuState::update_model(model)` without calling `close_submenu(0)` or `open_submenu`, keeping surviving submenu `Bar` handles and scroll offsets intact when provider sections arrive or change.
- Hardened `remap_submenu_path` (`crates/strata-components/src/context_menu/state.rs`) and `item_row_key` (`crates/strata-components/src/context_menu/view.rs`) to close submenus that become disabled, reject non-submenu items before pushing, and fall back to label matching when a submenu item has an empty `action` id.
- Added behavioral regression tests in `crates/strata-app/src/file_providers/tests.rs` and `crates/strata-components/src/context_menu/tests.rs` covering scroll-offset and `Bar`-handle preservation across provider section splices before/after an open submenu, deep-child truncation preserving parent submenu scroll, disabled/removed submenus, and anonymous submenus.

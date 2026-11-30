---
id: REM-03
title: "Reloading file providers leaves stale provider menu items visible and inert in open context menus"
status: fixed
severity: P1
area: remote
source_pass: pass1
category: "Rune Bug"
feature_nodes: [remote/file-providers/external, remote/file-providers/integrations]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-03: Reloading file providers leaves stale provider menu items visible and inert in open context menus

## Summary

Triggering a provider reload from Settings → Integrations (via Refresh, Install, Remove, or Enable/Disable) clears `open_menu.key` across all windows without splicing the old provider sections out of `app.menu.state`. Any context menu currently open in another window keeps displaying stale provider items that close the menu and silently do nothing when clicked, and newly loaded providers never appear in that open menu.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - Verified directly in `crates/strata-app/src/file_providers.rs:201-204,326-343,476-492` at `8c235cb5c` (multi-window simultaneous open menu + Settings reload requires two live windows, which single-window `qa-agent.sh` does not host concurrently).
  - Existing unit test `reload_before_first_poll_spawns_one_discovery_and_clears_open_menus_across_windows` (`crates/strata-app/src/file_providers/tests.rs:690-725`) asserts only `open_menu.key().is_none()` and never inspects `app.menu.state`.

## Reproduction Steps

1. Install and enable an external file provider (such as `mockcloud`) that supplies item context menu actions.
2. Open two Strata windows (Window A and Window B) pointing at a local folder.
3. In Window B, right-click a file so the item context menu is open and displays the provider's section and actions.
4. In Window A, open Settings → Integrations and click **Refresh** (or disable/remove the provider).
5. Observe Window B's open context menu and click one of the provider items.

## Expected vs Actual

- **Expected**: Matching `main`, reloading providers immediately retires and removes stale provider sections from any open context menu in sibling windows, while keeping the menu's `MenuKey` watcher alive so newly discovered providers populate the open menu once rediscovery completes.
- **Actual**: Window B's open context menu keeps displaying the stale provider section and rows. Clicking any stale provider item closes the menu and silently does nothing because `open_menu.take_activation` returns `None`, and newly installed/reloaded providers never populate that open menu.

## Root Cause

- `crates/strata-app/src/file_providers.rs:476-492`: `reload()` empties/restarts discovery on the shared hub and invokes `reset_for_reload()` on the calling window and every sibling window via `later.then(...)`.
- `crates/strata-app/src/file_providers.rs:201-204`: `reset_for_reload()` calls `self.open_menu.clear()`, which sets `self.key = None`, clears `self.sections`, and clears `self.leaves`—without calling `menus::splice_provider_sections` on `app.menu.state`.
- `crates/strata-app/src/file_providers.rs:326-333`: On every subsequent hub tick, `refresh_open_menu(app)` sees `app.file_providers.open_menu.key()` is `None` and immediately returns `false`, so `app.menu.state` is never reconciled.
- **Main reference**: `src/ui/file_providers.rs:468-476,886-917` (`MenuWatcher` retains its `MenuKey` while the popover stays open so the next tick clears removed sections and populates new ones).

## Proposed Fix

1. Change reload handling (`reset_for_reload` → a helper taking `&mut App`) so that when `app.menu.state.is_open()` and `app.file_providers.open_menu.key().is_some()`, it **retains** `open_menu.key` and calls `app.file_providers.open_menu.refresh(&mut app.menu.state, slot, (Vec::new(), HashMap::new()))` to immediately strip stale provider sections and clear `leaves`. When the menu is not open, call `open_menu.clear()`.
2. Keep `open_menu.key` alive so that subsequent ticks in `refresh_open_menu(app)` automatically request menus from newly discovered providers and splice them into the open menu.
3. Add a two-window offscreen test in `crates/strata-app/src/file_providers/tests.rs` that opens a context menu with provider sections in Window B, runs `reload()` in Window A, asserts stale provider sections are immediately removed from Window B's `app.menu.state.model()`, and asserts rediscovered providers repopulate Window B's open menu.

## Resolution

- Replaced `FileProviders::reset_for_reload` with `reset_window_for_reload(&mut App)` in `crates/strata-app/src/file_providers.rs`. When a window has an open context menu with an active `open_menu.key()`, reload now retains `open_menu.key` and immediately refreshes `app.menu.state` with empty provider sections and leaves (stripping stale provider rows and closing any open provider submenus) so rediscovered providers repopulate the still-open menu on subsequent ticks. When the menu is closed, `open_menu.clear()` runs as before.
- Cleared `open_menu` immediately on menu dismissal, non-provider menu activation, and opening the preview text menu (`crates/strata-app/src/menus.rs` and `file_providers::clear_menu`) so closing a menu before or during a reload prevents stale watcher state from repopulating an unrelated or closed menu.
- Added two-window offscreen regression tests in `crates/strata-app/src/file_providers/tests.rs` covering immediate stale-item and submenu removal, repopulation and activation with newly discovered providers, and menu dismissal before or during reload.

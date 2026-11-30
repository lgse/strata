---
id: BRW-NAV-03
title: "\"Remove from Recent\" context-menu action is missing"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/navigation/recent, browser/context-menu]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-03: "Remove from Recent" context-menu action is missing

## Summary

Inside `recent:///`, users have no way to remove entries from the desktop recent history. Although `strata-fs` still exposes `RecentRemovalState`, `recent_remove_entries`, and `FileEntry::recent_uri`, `strata-app` never wires the `"Remove from Recent"` context-menu action or command.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Searching `crates/strata-app/src/` for `Remove from Recent`, `recent_remove_entries`, and `RecentRemovalState` returns zero matches. The backend remains intact in `crates/strata-fs/src/adapters/local_files/recent.rs:242-287`. Additionally, `crates/strata-app/src/sidebar/places.rs:104-109` (`recent_available`) checks only whether GIO supports the `"recent"` URI scheme and omits `main`'s check for desktop recent-files tracking being enabled (`src/ui/window/sidebar_places.rs:33`).

## Reproduction Steps

1. Open Strata in a session with recent files (`recent:///`).
2. Click `Recent` in the sidebar (or press `Ctrl+L`, type `recent:///`, and press `Return`).
3. Right-click a single recent item, then select multiple recent items and right-click them.
4. Inspect the context menu actions.

## Expected vs Actual

- **Expected**: Single- and multi-selection context menus inside `recent:///` include `"Remove from Recent"` (for entries carrying `recent_uri`), which removes the selected entries from the desktop recent list without confirmation or touching the files on disk (`lgse/strata#1500`).
- **Actual**: `"Remove from Recent"` does not appear in any context menu, and `recent_remove_entries` is never invoked by `strata-app`.

## Root Cause

- `strata-next`: `crates/strata-app/src/menus.rs` has no `"remove-from-recent"` row or action handler, and `App` holds no `RecentRemovalState`.
- Secondary parity gap: `crates/strata-app/src/sidebar/places.rs:104-109` checks only `gio::Vfs::default().supported_uri_schemes()` without checking whether desktop recent-files tracking is enabled.
- `main` reference: `src/ui/browser/context_menu/item_menu.rs:298-306, 536-542`, `src/ui/browser/context_menu/item_options.rs:161, 174-182, 212, 341, 354`, and `src/ui/window/sidebar_places.rs:33`.

## Proposed Fix

1. Store a `RecentRemovalState` on `App` (or browser window state).
2. Register a `"remove-from-recent"` command/action that gathers `entry.recent_uri` from the active selection and calls `strata_fs::adapters::recent_remove_entries(&state, uris)` without showing a confirmation dialog.
3. Add `"Remove from Recent"` to single- and multi-selection menus in `crates/strata-app/src/menus.rs` when the active location is `recent:///` and at least one selected entry carries `recent_uri` (coordinated with location-gating work in `BRW-SEL-01`).
4. Check desktop recent-files tracking in `crates/strata-app/src/sidebar/places.rs:104-109` to match `main`.
5. Add unit/offscreen tests verifying `"Remove from Recent"` appears only in `recent:///` and removes selected URIs from recent history.

## Resolution

- Stored `RecentRemovalState` on `shell::Window` (window-scoped so tab switches preserve in-flight deduplication state).
- Added the `"remove-from-recent"` command in `crates/strata-app/src/commands/browser.rs` to gather `recent_uri` from the active `recent:///` selection and invoke `strata_fs::adapters::recent_remove_entries` asynchronously without confirmation or modifying target files on disk.
- Added `"Remove from Recent"` (`IconName::Recent`, localized in all 13 `data/locales/*.json` catalogs) to single- and multi-selection context menus in `crates/strata-app/src/menus.rs` when inside `recent:///` and every selected entry carries `recent_uri` (hidden outside `recent:///` and in chooser mode).
- Updated `crates/strata-app/src/sidebar/places.rs` (`RecentAvailability`) to check `org.gnome.desktop.privacy` `remember-recent-files` via `gio::SettingsSchemaSource` (defaulting to enabled when the schema or key is absent) alongside GIO `"recent"` VFS support.
- Added unit and offscreen tests in `crates/strata-app/src/menus/tests/gating.rs` and `crates/strata-app/src/sidebar/places/tests.rs`.

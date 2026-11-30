---
id: INT-10X-07
title: "Multi-window 10xer mode sync fails to update sibling windows' Live keymap"
status: fixed
severity: P1
area: integration
source_pass: pass1
category: "Rune Bug"
feature_nodes: [integration/10xer-mode, integration/10xer-mode/file-chooser]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-07: Multi-window 10xer mode sync fails to update sibling windows' `Live` keymap

## Summary

Each `strata-next` window owns its own `Live` keymap state (`app.window.live_keys`), caching `tenxer`, `typing`, and the active keymap. When one window toggles `tenxer_mode` via `Ctrl+Shift+M` or Settings, sibling browser windows and portal chooser windows follow the settings update via `shell::preferences::follow_another_window`, which never calls `live_keys(app).follow(...)`, leaving sibling windows' keymap resolution and `type_to_search_active()` permanently desynchronized from `settings.tenxer_mode`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/tenxer/keys.rs:89` calls `shell::live_keys(app).follow(shell::preferences(app))` only on the window that ran `toggle_mode`.
  - `crates/strata-app/src/shell/preferences.rs:149-180` (`follow_another_window`) syncs look, thumbnails, columns, list, sorts, settings dialog, view mode, and sidebar, but never calls `super::live_keys(app).follow(preferences(app))`.
  - `crates/strata-app/src/tenxer.rs:203-221` (`Tenxer::poll`) checks `shell::preferences(app).tenxer_mode` to run `end_session`, but likewise never calls `shell::live_keys(app).follow(...)`.

## Reproduction Steps

1. Open two Strata browser windows (Window A and Window B) in the same process with `tenxer_mode = false` and `type_to_search = true`.
2. In Window A, press `Ctrl+Shift+M` to enable 10xer mode (or toggle it in Settings → General).
3. Switch focus to Window B.
4. Observe that Window B's footer displays `10X`, but `shell::live_keys(window_b)` still holds `tenxer = false` and `typing = true`, causing `Map::active()` lookups and `type_to_search_active()` checks in Window B to diverge from `settings.tenxer_mode` (e.g., `ArchiveView` `letters`, `is_plain_letter_with_type_to_search`, and `KeyPress` catalog resolution).

## Expected vs Actual

- **Expected**: Matching `main`'s global preference manager (`src/ui/tenxer_mode.rs:15-56`), toggling `tenxer_mode` or `type_to_search` in any window immediately updates the active `Live` keymap (`Map::Tenxer` vs `Map::Default` and `type_to_search_active()`) in every sibling browser and chooser window.
- **Actual**: Only the initiating window updates `app.window.live_keys`; sibling windows retain stale `tenxer` and `typing` flags inside `Live`.

## Root Cause

- `crates/strata-app/src/shell/preferences.rs:149-180` (`follow_another_window`) omits `super::live_keys(app).follow(preferences(app))` (and `sync_live_preferences` at `lines 125-147` only updates look, date format, and preview).
- Because each window holds its own `Live` instance (`crates/strata-app/src/commands.rs:183-248`) and activates it on focus/dispatch, a sibling window that never calls `.follow(...)` overwrites the thread-local active keymap with stale `tenxer`/`typing` values whenever it receives input.
- Reference `main`: `src/ui/tenxer_mode.rs:15-56`.

## Proposed Fix

- Call `super::live_keys(app).follow(preferences(app));` inside `crates/strata-app/src/shell/preferences.rs::follow_another_window` (right after `app.window.settings.follow()` succeeds, alongside `sync_live_preferences`).
- Add a two-window unit test toggling `tenxer_mode` and `type_to_search` in Window A and asserting that after `follow_another_window` runs on Window B, `live_keys(window_b).tenxer_mode()` and `live_keys(window_b).type_to_search_active()` match Window A immediately.

## Resolution

- Synced and activated each window's `Live` keymap in `shell::preferences::follow_another_window`, `shell::chrome::on_window_focus`, `commands::run`, `tenxer::Tenxer::poll` (on `tenxer_mode` transitions), `shortcuts::refresh`, and the Settings General (`type_to_search`) and Keyboard (`keymap` / turn-off type-to-search) handlers.
- Added multi-window browser + chooser behavioral tests in `shell::tests` and `tenxer::keys::tests` verifying immediate `Live` synchronization (before redraw), live Shortcuts Reference updates, and 10xer/type-to-search key dispatch across sibling windows.

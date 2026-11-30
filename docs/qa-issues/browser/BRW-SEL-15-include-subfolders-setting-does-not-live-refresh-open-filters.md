---
id: BRW-SEL-15
title: "Toggling Include subfolders in Settings does not refresh active pane filters live"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/search/filter]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-15: Toggling **Include subfolders** in Settings does not refresh active pane filters live

## Summary

Changing **Settings → General → Include subfolders** (`filter_include_subfolders`) updates preferences in memory and on disk, but never triggers `filter::refresh_source_filter` in the current window or sibling windows. Any open `Ctrl+F` pane filter continues showing stale recursive or flat results until the user edits the query or closes and reopens the filter.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/general.rs:471-476`: `pref_switch` mutates `s.filter_include_subfolders = v` without notifying `filter`.
  - `crates/strata-app/src/filter/mod.rs:429, 465-470`: `filter::refresh_source_filter` is only invoked from `hidden_toggled` (`filter/mod.rs:461`) and chooser filter changes (`chooser/mod.rs:329`), never from Settings preference changes or cross-window preference sync (`shell/preferences.rs`).

## Reproduction Steps

1. Open Strata in a folder with a nested file `alpha-folder/note-b.md`, with **Include subfolders** enabled.
2. Press `Ctrl+F` and type `note-b` — observe `note-b.md` appears in the results.
3. Open **Settings → General** (or toggle the setting from a second Strata window) and turn **Include subfolders** OFF, then close Settings.
4. Observe the still-open pane filter continues listing `note-b.md` instead of re-running flat and dropping the nested match.

## Expected vs Actual

- **Expected**: Matching `main` (`lgse/strata#602`), toggling **Include subfolders** immediately refreshes active pane filters in every open window so results switch live between recursive and flat matching.
- **Actual**: Open pane filters ignore changes to `filter_include_subfolders` until the query is edited or the filter is reopened.

## Root Cause

- `crates/strata-app/src/settings_dialog/general.rs:471-476`: mutates `Preferences::filter_include_subfolders` with no hook into `filter::refresh_source_filter`.
- `crates/strata-app/src/filter/mod.rs`: `Filter` does not observe `filter_include_subfolders` transitions during preference updates or `shell::preferences` cross-window sync.
- Reference in `main`: `src/ui/browser_modes/search_options.rs`, `src/ui/browser/columns/search.rs`.

## Proposed Fix

1. Track the last-applied `filter_include_subfolders: bool` on `Filter` (or subscribe via `shell::preferences` change notification / `Filter::poll` across both local edits and cross-window preference reloads) and call `filter::refresh_source_filter(app)` whenever `preferences.filter_include_subfolders` changes while a non-forced-recursive, non-10xer filter is open.
2. Add a hosted test in `crates/strata-app/src/filter/tests.rs` opening a pane filter, toggling `filter_include_subfolders` on/off, and asserting nested results immediately disappear and reappear without editing the query text.

## Resolution

Tracked the last-observed `filter_include_subfolders` value on `Filter` and extended `sync_tenxer` into `filter::sync_preferences` (called from `Filter::poll`, `Filter::tab_shown`, and `shell::preferences::follow_another_window`). When `filter_include_subfolders` changes while a non-empty, non-10xer, non-forced-recursive `Shows::Replace` pane filter is open, `rerun_open_filter` restarts `FilterState` and flushes the search immediately so nested hits disappear or reappear live across local Settings toggles, parked tabs, and sibling windows without editing the query. Added offscreen regression tests in `crates/strata-app/src/filter/tests.rs` covering Columns, List, and Icons views via the Settings switch, cross-window preference sync, 10xer `f`/`s` scope preservation, and closed/empty filter no-ops.

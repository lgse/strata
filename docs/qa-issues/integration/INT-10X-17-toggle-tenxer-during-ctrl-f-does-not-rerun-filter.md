---
id: INT-10X-17
title: "Toggling 10xer mode while a Ctrl+F filter is open does not re-run the filter with fuzzy/default matching"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Parity Gap"
feature_nodes: [integration/10xer-mode/search]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-17: Toggling 10xer mode while a `Ctrl+F` filter is open does not re-run the filter with fuzzy/default matching

## Summary

Toggling 10xer mode (`Ctrl+Shift+M` or via Settings) while a `Ctrl+F` listing filter is open updates `app.filter.state.set_tenxer(tenxer)` but never re-runs the active query against the new matching algorithm (fuzzy matching when 10xer is ON vs substring matching when 10xer is OFF). The open filter continues showing stale results from the previous algorithm until the user manually edits the query.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-int-10x`, Columns view): started with `tenxer_mode = false` in a folder containing `readme.md`, pressed `{"key":"ctrl+f"}`, typed `{"type":"rdm"}` (0 substring matches → `"No matching files"`), then pressed `{"key":"ctrl+shift+m"}` to enable 10xer mode. The footer updated to `filter: rdm`, `10X` appeared, yet the listing remained stuck at `status#filter-status name="No matching files"` / `status#footer-count name="0 items"` instead of re-running fuzzy matching to display `readme.md`.
  - Source verified at `crates/strata-app/src/filter/mod.rs:1056-1065`.

## Reproduction Steps

1. Start `strata --qa` with `--pref tenxer_mode=false --pref view_mode=columns` in a folder containing `readme.md`.
2. Open the listing filter (`{"key":"ctrl+f"}`) and type a fuzzy-only query (`{"type":"rdm"}`); wait 300 ms and observe `0 items` (`"No matching files"`).
3. Press `{"key":"ctrl+shift+m"}` to enable 10xer mode and wait 300 ms.
4. Observe that `filter: rdm` stays open with `0 items` (`"No matching files"`) instead of re-running fuzzy matching and matching `readme.md`.

## Expected vs Actual

- **Expected**: Matching `main` (`lgse/strata#1403`), toggling 10xer mode while a `Ctrl+F` filter is open with a non-empty query immediately re-runs the filter using fuzzy matching (when enabling 10xer) or default substring matching (when disabling 10xer).
- **Actual**: `Filter::poll` updates the `tenxer` flag on `app.filter.state` without re-scheduling or re-running the query, leaving stale matches on screen.

## Root Cause

- `crates/strata-app/src/filter/mod.rs:1056-1065` (`Filter::poll`):
  ```rust
  let tenxer = shell::preferences(app).tenxer_mode;
  app.filter.state.set_tenxer(tenxer);
  ```
- `Filter::poll` does not compare the new `tenxer` value against the previous `app.filter.state.tenxer()` value and never calls `schedule(app, text)` (or re-runs in-place filtering) when the mode changes while a filter query is active.

## Proposed Fix

- In `crates/strata-app/src/filter/mod.rs::Filter::poll`, capture `let was_tenxer = app.filter.state.tenxer();` before calling `app.filter.state.set_tenxer(tenxer);`.
- When `was_tenxer != tenxer` and the filter is open with a non-empty query (`let query = app.filter.state.text().to_owned(); !query.trim().is_empty()`), re-run the active filter (`schedule(app, query)` / in-place re-filter) so results immediately switch between fuzzy and substring matching.
- Note: ensure toggling 10xer OFF still respects `tenxer::end_session`'s `filter::end_tenxer_filters` (closing 10xer `f`/`s` filters while re-running any default `Ctrl+F` filter if retained).
- Add an offscreen test with `readme.md` and query `"rdm"` asserting that toggling `Ctrl+Shift+M` ON immediately yields `readme.md`.

## Resolution

Updated `sync_tenxer` in `crates/strata-app/src/filter/mod.rs` to re-run any open non-empty filter when `tenxer_mode` flips in both `Shows::Replace` (local folders) and `Shows::InPlace` (non-local locations) modes by restarting `FilterState` and flushing the search immediately (`searching` + `flush_search`) instead of only re-filtering `Shows::InPlace`. When `tenxer_mode` flips off while a 10xer-owned `f`/`s` filter is open, `sync_tenxer` skips restarting it so `Tenxer::poll`'s `end_session` -> `end_tenxer_filters` closes it cleanly without starting a wasted search, while retained `Ctrl+F` filters immediately re-run with substring matching. Added offscreen regression tests in `crates/strata-app/src/filter/tests.rs` covering Columns, List, and Icons views, `Ctrl+Shift+M` and preference-driven toggles, 10xer `f`/`s` cleanup on disable, and closed/empty filter no-ops.

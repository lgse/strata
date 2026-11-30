---
id: BRW-SEL-08
title: "F5 refreshes all open columns in Icons and List instead of only the active pane"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/directory-monitoring]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-08: `F5` refreshes all open columns in Icons and List instead of only the active pane

## Summary

Pressing `F5` (`refresh`) invokes `app.browser.refresh_all()` unconditionally regardless of the active view mode. When the user previously descended through multiple columns (potentially including slow or remote ancestor directories) and switched to Icons or List view, pressing `F5` unnecessarily reloads every hidden ancestor column instead of only reloading the active pane.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/commands/browser.rs:38-50` (`refresh`): when `call.on` is `On::Focus`, `column` is `None`, and line 47 unconditionally calls `app.browser.refresh_all()` without checking `shell::shown_view(app)`.

## Reproduction Steps

1. Start Strata in Columns view and descend through 3 nested directories (`depth 0` → `depth 1` → `depth 2`), e.g. with a mock `FileSource` that counts `list_directory` calls per path.
2. Switch to List (`Ctrl+3`) or Icons (`Ctrl+2`) view.
3. Press `F5` (`{"key":"F5"}`).
4. Observe `list_directory` is called for all 3 columns (`depth 0`, `1`, `2`) instead of only the active folder (`depth 2`).

## Expected vs Actual

- **Expected**: Matching `main` (`src/ui/browser/view_state.rs:115-121`), `F5` calls `app.browser.refresh_all()` in Columns view and `app.browser.reload_active()` in Icons and List views.
- **Actual**: `F5` calls `app.browser.refresh_all()` in every view mode, reloading hidden ancestor columns in Icons and List.

## Root Cause

- `crates/strata-app/src/commands/browser.rs:38-50`:
  ```rust
  match column {
      Some(depth) => app.browser.retry_column(depth),
      None => app.browser.refresh_all(),
  }
  ```
  `None` (used by `On::Focus`, i.e., `F5`) never checks whether the active view is Columns vs Icons/List.
- Reference in `main`: `src/ui/browser/view_state.rs:115-121`.

## Proposed Fix

1. In `crates/strata-app/src/commands/browser.rs:45-48`, check whether `shell::shown_view(app)` is Columns (e.g., `shell::shown_view(app).is_some_and(|v| v.id == "columns")`): call `app.browser.refresh_all()` in Columns and `app.browser.reload_active()` in Icons and List.
2. Add a hosted test in `crates/strata-app` navigating deep in Columns, switching to Icons and List, pressing `F5`, and asserting only the active depth is reloaded while ancestor columns are untouched.

## Resolution

Updated `crates/strata-app/src/commands/browser.rs::refresh` so `On::Focus` (`F5`) calls `app.browser.refresh_all()` only when Columns view is active (`shell::shown_view(app).is_some_and(|view| (view.shows)("columns"))`) and calls `app.browser.reload_active()` in Icons and List views, matching `main`. Added hosted regression tests in `crates/strata-app/src/commands/tests/refresh_scope.rs` verifying reload counts across Columns, Icons, and List (including failed-pane recovery).

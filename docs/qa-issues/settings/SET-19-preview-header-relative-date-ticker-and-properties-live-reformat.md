---
id: SET-19
title: "Open Preview panel header lacks 30 s relative-date refresh, and open Properties dialog does not live-reformat timestamps"
status: fixed
severity: P3
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/preferences/date-format]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-19: Open Preview panel header lacks 30 s relative-date refresh, and open Properties dialog does not live-reformat timestamps

## Summary

While List view (Modified & Created), Columns tooltips, Icons tooltips, and the Footer all live-reformat on `date_format` changes and tick every 30 seconds in Relative mode, two surfaces lag behind `main`: an open Preview panel header does not run a 30-second relative-date refresher, and an open Properties dialog formats its `Modified` timestamp only once on open/query and never updates when `date_format` changes from another window.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/preview/mod.rs:157-176`: `preview::refresh_header()` is called only from `preview::sync_preferences()` (on explicit preference change) and when loading a new file — `Preview::poll` has no 30-second `list::dates::Dates` relative-date ticker.
  - `crates/strata-app/src/properties.rs:344-349, 400-402`: `initial_modified_text()` and `apply_info()` format `modified_date_for_seconds(..., DateDisplay::Full)` into `single.modified: String` without storing the raw Unix timestamp or subscribing to `date_format` changes from `shell::sync_live_preferences`.

## Reproduction Steps

1. **Preview header relative refresh**: Set `Modified date format` to `Relative`, open the Preview panel on a recently modified file (`"Just now"` or `"1 minute ago"`), leave it open for >60 seconds without changing selection, and observe that the Preview header timestamp stays frozen while the List view row updates every 30 s.
2. **Properties live reformat**: Open two Strata windows; open `Properties` (`Alt+Return`) on a file in Window A; change `Modified date format` (`Relative` → `ISO` → `Long`) in Window B's Settings. Observe that Window A's open Properties dialog keeps the old timestamp format until closed and reopened.

## Expected vs Actual

- **Expected**: Every modified-time surface — including open Preview panel headers and open Properties dialogs — refreshes every 30 seconds in Relative mode and reformats live when `date_format` changes (`main`: `src/ui/modified_date.rs`, `lgse/strata#1102`).
- **Actual**: Open Preview headers never tick every 30 seconds in Relative mode, and open Properties dialogs never reformat when `date_format` changes while open.

## Root Cause

- `crates/strata-app/src/preview/mod.rs:157-176` and `Preview::poll`: `refresh_header()` is never invoked on a 30-second timer when `header_source.is_some()` and `DateFormat::Relative` is active.
- `crates/strata-app/src/properties.rs:344-349, 400-402`: `Single` stores only the pre-formatted `modified: String` rather than retaining `modified_unix_seconds: Option<i64>`, and `crates/strata-app/src/shell/preferences.rs:137-147` (`sync_live_preferences`) never notifies `properties` to reformat timestamps.
- `main` reference: `src/ui/modified_date.rs` (`lgse/strata#1102`).

## Proposed Fix

1. Add a 30-second `list::dates::Dates` ticker to `Preview::poll` (`crates/strata-app/src/preview/mod.rs`) calling `refresh_header(app)` whenever `app.preview.header_source.is_some()` and `DateFormat::Relative` is active.
2. Store `modified_unix_seconds: Option<i64>` on `properties::Single` (`crates/strata-app/src/properties.rs`), add a `properties::sync_date_format(app)` helper (and 30 s ticker if Relative is used in Properties), and invoke it from `shell::sync_live_preferences`.
3. Add unit tests verifying Preview header relative refresh after 30 s and live Properties timestamp reformatting across `Relative` / `ISO` / `Long` switches.

## Resolution

- Added a 30-second `list::dates::Dates` ticker to `Preview::poll` (`crates/strata-app/src/preview/mod.rs`) that refreshes the preview header only when the drawer is open and not suspended, `header_source` has a known modification timestamp, and `DateFormat::Relative` is active, and disarms immediately when closed, suspended, hidden across tabs, or switched away from `Relative`. `preview::refresh_header` now compares the rebuilt `HeaderInfo` before mutating to avoid redundant rebuilds.
- Stored `modified_unix_seconds: Option<i64>` on `properties::Single` (`crates/strata-app/src/properties.rs`) from both initial entry metadata and async GIO `apply_info` results, added `properties::sync_date_format(app)`, and wired it into `shell::sync_live_preferences` (`crates/strata-app/src/shell/preferences.rs`). Because `Properties` uses `DateDisplay::Full` (which renders an absolute timestamp in all `DateFormat` modes, matching `main`), no 30-second clock ticker is needed on `Properties`.
- Added behavioral unit tests in `crates/strata-app/src/preview/tests/relative_date.rs`, `crates/strata-app/src/properties/tests.rs`, and `crates/strata-app/src/list/dates/tests.rs`.

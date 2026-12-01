---
id: QA2-APP-09
title: "A11y & footer polish: bare integer live-region count, unnamed Columns label#status, and whole-string footer ellipsizing"
status: fixed
severity: P3
area: app
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [app/accessibility, app/shortcut-reference]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-APP-09: A11y & footer polish: bare integer live-region count, unnamed Columns label#status, and whole-string footer ellipsizing

## Summary

Three minor accessibility and footer truncation issues affect `app/accessibility` and `app/shortcut-reference`:
1. In F1 Shortcut Reference search, `status#shortcuts-status` announces bare integers (`"1"`, `"2"`) rather than a localized count phrase (e.g., `"2 matching shortcuts"`).
2. Every idle Columns pane exposes an unnamed `8×1` `label#status role="label"` node in the AccessKit tree.
3. On narrow windows (`420×320`), single-file footer middle-ellipsizing applies to the combined `"{name} ({size}) — {date}"` string instead of only `{name}`, eating the file extension and file size.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`):
    1. F1 search `"del"`: `status#shortcuts-status role="status bar" name="2" (12,168 0x0)`.
    2. Default Columns view: `label#status role="label" (201,36 8x1)` (no `name=`).
    3. Narrow `420×320` with long filename + `Files on clipboard`: `status#footer-count` renders the entire `"a_very_long_filename_..._end.txt (15 B) — Nov 14, 2023"` through a single `.truncate_middle()` text node in `133 px`, eliding out the file extension and `(15 B)`.

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"query":"tree"}
   ```
   Observe `label#status role="label" (201,36 8x1)` inside the Columns pane.
2. Open F1 and type a filter query:
   ```json
   {"key":"F1"}
   {"type":"del"}
   {"query":"tree"}
   ```
   Observe `status#shortcuts-status role="status bar" name="2"`.
3. Select a file with a long filename, press `Ctrl+C`, and resize to `420×320`:
   ```json
   {"key":"Escape"}
   {"select":{"entry":"a_very_long_filename_for_testing_narrow_footer_ellipsizing_end.txt"}}
   {"key":"ctrl+c"}
   {"resize":{"width":420,"height":320}}
   ```
   Capture a screenshot and observe the footer middle-ellipsizing across the whole `"{name} ({size}) — {date}"` string, dropping the extension and size.

## Expected vs Actual

- **Expected**:
  1. `status#shortcuts-status` announces a localized descriptive phrase (e.g., `"2 matching shortcuts"` / `"1 matching shortcut"`).
  2. Empty collection live-region status placeholders are omitted or `a11y_hidden()` until they carry a real announcement, avoiding unnamed `label#status` nodes.
  3. Single-file footer text middle-ellipsizes the filename segment while keeping `({size}) — {date}` intact when space allows.
- **Actual**:
  1. `shortcuts/data.rs:120` formats `count` as `integer(count as u64)` (bare `"2"`).
  2. `collection/element/a11y.rs:86-96` always emits `text(line.to_owned()).key(STATUS).live_region(LiveRegion::Polite)` even when `line` is empty.
  3. `footer/bar.rs:237-247` places the concatenated string into a single `.truncate_middle()` `text(...)` element.

## Root Cause

- `crates/strata-app/src/shortcuts/data.rs:120`: `count: std::rc::Rc::new(|count| integer(count as u64))`.
- `crates/strata-components/src/collection/element/a11y.rs:86-96`: `status(line: &str)` mounts `text(line.to_owned()).key(STATUS).live_region(LiveRegion::Polite)` unconditionally even when `line.is_empty()`.
- `crates/strata-components/src/footer/bar.rs:235-248` and `crates/strata-components/src/footer/count.rs:213-225`: concatenates `{name}`, `({size})`, and `— {date}` into one flat `String` before applying `.truncate_middle()`.

## Proposed Fix

- Update `crates/strata-app/src/shortcuts/data.rs:120` to return a localized count phrase (e.g., pluralized `"%{count} matching shortcut"` / `"%{count} matching shortcuts"`).
- In `crates/strata-components/src/collection/element/a11y.rs:86-96`, give the live status node `.role("status")` and omit/hide its label when `line.is_empty()` (matching `footer/reference/view.rs:388-397`) so idle Columns panes do not expose unnamed `label#status` nodes.
- In `crates/strata-components/src/footer/bar.rs:235-248` (and `count.rs`), split single-selection footer rendering into a shrinkable `.truncate_middle()` filename segment followed by a non-shrinking ` ({size}) — {date}` metadata suffix (while keeping the full combined accessible `.label(...)` on the outer `role("status")` container).
- Add unit tests covering F1 live-region phrasing, idle collection a11y tree cleanliness, and narrow footer single-file truncation.

## Resolution

- Added localized pluralized `counts.shortcuts` and `counts.matching_shortcuts` entries across all 13 locales in `data/locales/counts.json`, added `ReferenceLabels::matches` for `status#shortcuts-status` live-region announcements (keeping compact numeric badges untouched and updating category/heading accessible descriptions to use `counts.shortcuts`), and wired both in `crates/strata-app/src/shortcuts/data.rs`.
- Updated `collection::element::a11y::status` to omit the live-region element when the announcement line is empty and give non-empty announcements `.role("status").live_region(LiveRegion::Polite)`, eliminating unnamed `label#status` nodes in idle Columns/List/Icons panes.
- Added `Count::suffix` and `Count::parts()` in `crates/strata-components/src/footer/count.rs` and split single-selection `footer-count` rendering in `crates/strata-components/src/footer/bar.rs` into a shrinkable `.truncate_middle()` filename span followed by a metadata suffix span (both `.a11y_hidden()`) inside a `role("status")` container carrying the full combined `.label(...)`.
- Added behavioral unit tests covering all three fixes across `strata-components` and `strata-app`.

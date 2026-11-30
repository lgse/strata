---
id: BRW-SEL-14
title: "Pane filter never shows partial-search status or reason when indexing stops early"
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

# BRW-SEL-14: Pane filter never shows partial-search status or reason when indexing stops early

## Summary

When a pane filter (`Ctrl+F`) search stops early due to an entry limit, time limit, depth limit, or unreadable subdirectories, `strata-fs` includes `batch.coverage` on the delivered `Batch`. In `strata-next`, `filter::delivered` ignores `batch.coverage` completely, and `filter::status` only ever shows `"Searching…"` or `"No matching files"` when results are empty, hiding partial-search warnings from users.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/filter/mod.rs:531-554` (`delivered`): never reads `batch.coverage`.
  - `crates/strata-app/src/filter/mod.rs:711-740` (`status`, `status_element`): returns `Some(...)` only when `results(app).source.is_empty()`, returning `"Searching…"` or `"No matching files"` only.
  - Contrast with `crates/strata-app/src/palette/search.rs:135-137`, where Ctrl+K properly forwards `batch.coverage.message()` when `batch.coverage.is_partial()`.

## Reproduction Steps

1. Set a low search entry limit (e.g., Settings → General → Search & filtering → entry limit, or a directory containing an unreadable `000` subfolder with **Include subfolders** enabled).
2. Open the pane filter (`Ctrl+F`) and enter a query matching either some files or no files.
3. Observe no partial-search message (and no `"Raise the limits in Settings → General → Search & filtering."` hint) appears in the filter band or status area.

## Expected vs Actual

- **Expected**: Matching `main` (`lgse/strata#1667`), when `batch.coverage.is_partial()` is true, the pane filter displays `batch.coverage.message()` (including the Settings hint for limit-caused truncation) both when partial results are shown and when zero matches were found.
- **Actual**: `batch.coverage` is discarded; partial results show no warning and empty truncated searches show only `"No matching files"`.

## Root Cause

- `crates/strata-app/src/filter/mod.rs:531-554`: `delivered()` drops `batch.coverage` without storing it on `Filter`.
- `crates/strata-app/src/filter/mod.rs:711-720`: `status()` short-circuits to `None` whenever `results(app).source` is non-empty and never incorporates `SearchCoverage::message()`.
- Reference in `main`: `src/ui/inline_search.rs`, `src/ui/browser/columns/search.rs`, `src/ui/browser_modes/filter.rs`.

## Proposed Fix

1. Store `coverage: SearchCoverage` on `Filter` in `crates/strata-app/src/filter/mod.rs` (updated in `delivered()`, reset in `stop()`/`closed()`).
2. Render `coverage.message()` in the pane filter status banner/footer whenever `coverage.is_partial()`, both alongside non-empty hits and combined with `"No matching files"` when empty, across Columns, Icons, and List.
3. Add a unit/hosted test in `crates/strata-app/src/filter/tests.rs` feeding a `Batch` with partial `SearchCoverage` and asserting the localized status text is exposed with `role="status"`.

## Resolution

Stored `SearchCoverage` on `Filter` (updated from each accepted search `Batch` and cleared on stop, close, in-place filtering, restart, or new worker generation), exposed `coverage.message()` as a semantic `role="status"` notice banner above non-empty filter hits across Columns, Icons, and List, and combined it with `"No matching files"` via `join_sentences` when a partial search yields zero matches. Added offscreen regression tests in `crates/strata-app/src/filter/tests.rs` covering non-empty hits, zero matches, complete/close/reopen cleanup, and a live low-`search_entry_limit` search.

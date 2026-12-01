---
id: BRW-VIEW-29
title: "In Recent under a non-Recency sort, the 'Folders first' menu row stays enabled despite being a no-op"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/view-modes/sorting]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-29: In Recent under a non-Recency sort, the "Folders first" menu row stays enabled despite being a no-op

## Summary

In both `main` (`lgse/strata#2074`) and `strata-next`, when viewing `recent:///` under a sort key other than **Recency** (e.g., **Name** or **Size**), the **Sort by** popover leaves the **Folders first** menu row enabled even though `Browser::toggle_folders_first` ignores `recent:///`. Clicking **Folders first** does nothing, presenting a live-looking control that is a silent no-op.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/sort/menu.rs:91-93` at `8c235cb5c`:
  ```rust
  fn folders_live(&self) -> bool {
      self.prefs.sort_key != SortKey::Recency
  }
  ```
  `Shown` does not check `!location.is_recent_root()`, matching the same bug in `main` (`src/ui/browser/pane_header/sort_menu.rs:218-219`, tracked in `features/browser/view-modes/sorting.md:131`, `lgse/strata#2074`).

## Reproduction Steps

1. Navigate to **Recent** (`recent:///`).
2. Open the **Sort by** popover (`Choose sort field`) and switch the sort key from **Recency** to **Size** or **Name**.
3. Reopen the **Sort by** popover and observe that **Folders first** appears enabled and focusable.
4. Click **Folders first**: nothing changes (and its checkmark state does not toggle).

## Expected vs Actual

- **Expected**: In `recent:///` (which contains only recent files and where `toggle_folders_first` is a no-op), **Folders first** is disabled regardless of the selected sort field.
- **Actual**: `folders_live()` only checks `self.prefs.sort_key != SortKey::Recency`, leaving **Folders first** enabled as a dead control whenever `recent:///` is sorted by Name, Size, Modified, etc.

## Root Cause

- `crates/strata-app/src/sort/menu.rs:91-93`: `Shown::folders_live(&self)` checks only `self.prefs.sort_key != SortKey::Recency` without checking whether the target column's location is `recent:///`.
- Same bug in `main`: `src/ui/browser/pane_header/sort_menu.rs:218-219` (`lgse/strata#2074`).

## Proposed Fix

- Record `is_recent: bool` (`location.is_recent_root()`) on `Shown` in `crates/strata-app/src/sort/menu.rs` and update `folders_live(&self)` to:
  ```rust
  fn folders_live(&self) -> bool {
      !self.is_recent && self.prefs.sort_key != SortKey::Recency
  }
  ```
- Add a regression test in `crates/strata-app/src/sort/tests.rs` opening the Sort by menu in `recent:///` sorted by Size and asserting **Folders first** is disabled and omitted from `stops()`.

## Resolution

- Recorded `is_recent: bool` (`location.as_ref().is_some_and(|at| at.is_recent_root())`) on `Shown` in `crates/strata-app/src/sort/menu.rs` and updated `Shown::folders_live(&self)` to `!self.is_recent && self.prefs.sort_key != SortKey::Recency`, matching `Browser::toggle_folders_first`.
- Added behavioral offscreen regression tests in `crates/strata-app/src/sort/tests.rs` (`folders_first_stays_disabled_in_recent_under_non_recency_sorts` and `folders_first_stays_enabled_in_normal_directory_sorted_by_size`) verifying that **Folders first** is disabled and omitted from keyboard `stops()` in `recent:///` under Recency, Size, and Name sorts while remaining enabled and interactive in normal directories sorted by Size.

---
id: BRW-SEL-17
title: "Shared search/filter bugs still present in Rune: walk bypasses mount lanes and chooser Ctrl+K footer says \"open\""
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/search, browser/search/filter]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-17: Shared search/filter bugs still present in Rune: walk bypasses mount lanes and chooser Ctrl+K footer says `"open"`

## Summary

Of the four known `main` search/filter bugs audited for `strata-next`, two GTK-specific bugs are **fixed/avoided in Rune** (`lgse/strata#1871` stale Shift+arrow range origin on filter results, and `lgse/strata#1544` reload briefly hiding the List/Icons filter field), while two shared bugs remain **still present in Rune**:
1. Search index walks in `crates/strata-fs/src/services/search/walk.rs` bypass per-mount request lanes and can stall on dead network mounts (`lgse/strata#1729`).
2. Inside the portal file chooser, the `Ctrl+K` global search footer still renders the `Enter` hint as `"open"` instead of revealing/selecting in the chooser (`lgse/strata#2802`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/palette/search.rs:71-88` (`hints()`): line 78 unconditionally emits `Hint::icon(IconName::Enter, tr("open"))` without inspecting `app.browser.is_chooser_mode()`.
  - `crates/strata-fs/src/services/search/walk.rs`: unchanged from `main`; walks directories directly without routing through `mount_lanes`.
  - Fixed GTK bugs verified avoided in `crates/strata-app/src/filter/pane.rs:154-182` (`band` stays mounted across listing reloads, and `PaneHits` uses unified `Selection::anchor`).

## Reproduction Steps

1. **Chooser Ctrl+K hint (`lgse/strata#2802`)**: Open Strata in portal file chooser mode (`--portal`), press `Ctrl+K`, and inspect the footer `Enter` hint — it displays `"open"` even though pressing `Enter` in chooser search reveals/selects the entry in the chooser rather than launching it externally.
2. **Mount-lane bypass (`lgse/strata#1729`)**: Mount an unresponsive network filesystem inside a searchable tree and invoke `Ctrl+K` or recursive `Ctrl+F`; observe the search walk thread blocks directly on the dead mount rather than honoring mount request lanes.

## Expected vs Actual

- **Expected**:
  1. In file chooser mode, `Ctrl+K`'s `Enter` footer hint reflects chooser reveal/select behavior rather than `"open"`.
  2. Search walks crossing into network mounts respect `strata-fs` mount request lanes / stall limits.
- **Actual**:
  1. `palette/search.rs:78` unconditionally displays `"open"` in both browser and file chooser modes.
  2. `crates/strata-fs/src/services/search/walk.rs` bypasses mount request lanes.

## Root Cause

- `crates/strata-app/src/palette/search.rs:71-88`: `hints()` takes no `chooser: bool` parameter and unconditionally builds `Hint::icon(IconName::Enter, tr("open"))`.
- `crates/strata-fs/src/services/search/walk.rs`: shared with `main` (`lgse/strata#1729`), performs direct directory traversal outside `mount_lanes`.
- Reference in `main`: `src/ui/search/panel.rs` (`lgse/strata#2802`), `crates/strata-fs/src/services/search/walk.rs` (`lgse/strata#1729`).

## Proposed Fix

1. Pass `is_chooser_mode()` into `palette/search.rs::mode` / `hints()` and show the appropriate chooser verb (e.g., `"select"` / `"show in folder"`, matching the `lgse/strata#2802` decision) when in portal file chooser mode.
2. Coordinate mount-lane awareness or dead-mount exclusion in `crates/strata-fs/src/services/search/walk.rs` as part of `lgse/strata#1729`.
3. Add a unit test in `crates/strata-app/src/palette/tests.rs` asserting the chooser footer `Enter` hint text.

## Resolution

- Passed `app.browser.is_chooser_mode()` into `palette::search::mode` and `palette::search::hints` (`crates/strata-app/src/palette/{mod,search,jump}.rs`) so the `Ctrl+K` footer `Enter` hint renders localized `"select"` in portal file chooser mode while keeping `"open"` in normal browser mode, and localized `"select"` across all 13 `data/locales/messages/*.json` catalogs.
- Routed search directory walks (`crates/strata-fs/src/services/search/{walk,directory,mount_lane}.rs`) through `mount_lanes` (`Class::Interactive`), keeping local walks on a single reused lane admission with zero per-directory overhead while dropping parent lane tickets before entering nested or sibling mounts so stalled mounts are skipped immediately without tripping healthy parents.
- Isolated remote/FUSE directory slices onto a single lazily-spawned reusable worker bounded by `mount_lanes::STALLED_AFTER` without progress so a newly stalling network mount marks its lane `Stalled`, prevents follow-up worker pile-up, reports `SearchCoverage.unreadable`, and lets the walk continue indexing healthy local folders; also routed symlink target stats through `mount_lanes::Progress::reach` with a stalled-target precheck.
- Added behavioral regression tests in `crates/strata-app/src/palette/tests.rs` and `crates/strata-fs/src/services/search/tests/mount_lanes.rs`.

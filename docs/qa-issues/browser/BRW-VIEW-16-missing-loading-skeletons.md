---
id: BRW-VIEW-16
title: "Loading skeletons are not implemented; slow loads (> 150 ms) render a blank viewport"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes, browser/view-modes/list/column-layout]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-16: Loading skeletons are not implemented; slow loads (> 150 ms) render a blank viewport

## Summary

In `main`, directories that take longer than the 150 ms grace period to load display an inert, unselectable loading skeleton shaped like the active view mode (Columns rows, Icons tile grid, or List rows following the saved column order and visibility). In `strata-next`, `Surface` tracks the 150 ms `GRACE` timer, but marks the loading status as `drawn = false`, causing Columns, Icons, and List to render a completely blank viewport until entries arrive.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-app/src/surface.rs:16, 79-94`: `GRACE = Duration::from_millis(150)` arms `announced = true`, and line 90 returns `Some((Cow::Borrowed(&self.loading), false))` (`drawn == false`).
  - `crates/strata-app/src/columns/view.rs:46-54` and `crates/strata-app/src/single/mod.rs:179-185`: filter status elements with `.filter(|(_, drawn)| *drawn)`, discarding the loading state so zero visible placeholder or skeleton is rendered.
  - Searching all crates in `strata-next` for `skeleton` / `shimmer` returns zero implementations.

## Reproduction Steps

1. Open a slow-loading directory (e.g., an SFTP/SMB share, a mock slow filesystem taking > 500 ms to enumerate, or a very large uncached network directory) in **Columns** (`Ctrl+1`), **Icons** (`Ctrl+2`), and **List** (`Ctrl+3`) views.
2. Wait past 150 ms before entries arrive.
3. Observe that the listing viewport remains completely empty/blank until the first batch of entries arrives (with only an accessible `"Loading"` description and Columns' small header spinner).

## Expected vs Actual

- **Expected** (`main` `src/ui/loading_skeleton.rs`, `src/ui/loading_skeleton/**`, `src/ui/browser_modes/pane_shell.rs`): Fast loads (< 150 ms) show no skeleton; loads taking > 150 ms render view-shaped, unselectable loading skeletons (Columns rows, Icons grid tiles, or List columns matching saved `ColumnLayout` order, visibility, and Content density) until entries arrive.
- **Actual**: Slow loads render a blank listing viewport across all three view modes because loading skeletons are unimplemented and `Surface::status` sets `drawn = false`.

## Root Cause

- `crates/strata-app/src/surface.rs:79-94`: `status()` returns `(Cow::Borrowed(&self.loading), false)` once `announced` is true, and `drawn()` (`lines 119-140`) only builds empty/error text pages.
- `crates/strata-app/src/columns/view.rs:46-54` and `crates/strata-app/src/single/mod.rs:179-185`: omit any visual element when `drawn == false`.
- Reference in `main`: `src/ui/loading_skeleton.rs`, `src/ui/loading_skeleton/**`, `src/ui/browser_modes/pane_shell.rs`.

## Proposed Fix

- Build view-shaped, inert, non-focusable, unselectable loading skeleton components in `strata-components` (Columns row skeletons, Icons tile skeletons, List row skeletons respecting `ColumnLayout` order/visibility, widths, and Content density, respecting `look.animations` / `reduced_motion`).
- Mount the corresponding skeleton in `columns/view.rs` and `single/mod.rs` whenever `Surface` reports an announced loading state (`reading(listing) && announced` after `GRACE = 150 ms`).
- Add offscreen tests verifying: (1) fast loads (< 150 ms) render no skeleton, (2) slow loads (> 150 ms) render the matching view-shaped skeleton (including reordered/hidden List columns), and (3) skeleton elements cannot be clicked, hovered, or selected.

## Resolution

Implemented view-shaped, inert, non-focusable loading skeletons (`ColumnsSkeleton`, `IconsSkeleton`, and `ListSkeleton`) in `crates/strata-components/src/skeleton/`, styled strictly with semantic `Look` / `Kit` tokens and a discrete opacity pulse cycle that respects both `look.animations` and system reduced motion. Exposed `ListTable::resolved_columns()` so `ListSkeleton` matches live saved `ColumnLayout` order, visibility, widths, and Content density. Updated `Surface::status()` to distinguish `Pending`, `Loading`, `Empty`, and `Failed` states and mounted the matching skeleton in `columns/view.rs`, `single/mod.rs`, `icons/part.rs`, and `list/part.rs` once a read outlasts the 150 ms `GRACE` window while keeping fast loads blank and kept-listing refreshes showing existing entries. Added behavioral unit and offscreen tests in `crates/strata-components/src/skeleton/tests.rs` and `crates/strata-app/src/surface/tests.rs`.

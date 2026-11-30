---
id: BRW-VIEW-18
title: "Administrator 'Browsing as administrator...' lock notice banner is never rendered"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes, browser/view-modes/columns]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-18: Administrator "Browsing as administrator..." lock notice banner is never rendered

## Summary

In `main` (`lgse/strata#1837`), browsing an `admin://` location displays a persistent lock-icon warning banner reading `"Browsing as administrator. New items belong to root, and deleted items skip Trash."` above the Icons and List listings and on the root column in Columns view. In `strata-next`, this safety banner is completely absent across all three view modes, leaving users without prominent warning that newly created files are root-owned and deletions permanently bypass Trash.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`: searching the entire workspace for `"Browsing as administrator"` returns zero matches. `Location::is_administrator()` is checked in `strata-app` for thumbnails, trash, DnD, and open-with gating, but never triggers a banner in Columns, Icons, or List.

## Reproduction Steps

1. Open an `admin://` folder (e.g., via Location Bar `Ctrl+L` → `admin:///etc`, or via **Open as Administrator** on an unreadable root-owned directory).
2. View the location in **Columns** (`Ctrl+1`), **Icons** (`Ctrl+2`), and **List** (`Ctrl+3`) modes.
3. Observe that no administrator warning banner appears above the listing in any view mode.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/presentation.rs:178-190`, `src/ui/browser/columns/append/shell.rs`, `src/ui/browser_modes/pane_shell.rs`, `lgse/strata#1837`): A persistent lock-icon notice banner reading `"Browsing as administrator. New items belong to root, and deleted items skip Trash."` renders above the listing in Icons and List whenever `location.is_administrator()`, and on column depth `0` only in Columns view (wrapping cleanly at narrow widths such as 400 px).
- **Actual**: Zero administrator warning banner is rendered in Columns, Icons, or List.

## Root Cause

- The administrator notice banner from `main`'s `src/ui/browser/presentation.rs:178-190` was never ported into `crates/strata-app/src/columns/` or `crates/strata-app/src/single/`.

## Proposed Fix

- Add a reusable listing notice banner helper (shared with `BRW-VIEW-17`'s stalled-mount banner slot) displaying a lock icon (`IconName::Lock`) and wrapped text `tr("Browsing as administrator. New items belong to root, and deleted items skip Trash.")` with appropriate status/note semantics.
- Mount it above the listing in Icons and List when `column.location().is_administrator()`, and on column `depth == 0` only in Columns view when `column.location().is_administrator()`.
- Add offscreen tests in Columns, Icons, and List (including narrow 400 px width and verifying depth > 0 child columns in Columns view do not duplicate the banner).

## Resolution

- Extended `surface::Surface` and `surface::notices` (via `surface::NoticeSlot`) to render the persistent `role("status")` administrator warning banner with `IconName::Lock` and `tr("Browsing as administrator. New items belong to root, and deleted items skip Trash.")` stacked below any stalled-mount notice.
- Enabled the administrator notice on `depth == 0` only in Columns (`columns/view.rs`) and on the active pane in Icons and List (`single/mod.rs`) whenever `listing.location().is_administrator()`, preserving visibility across `Load::Failed(_)` to match `main`.
- Added translations for `"Browsing as administrator. New items belong to root, and deleted items skip Trash."` across all 13 `data/locales/*.json` catalogs.
- Added offscreen behavioral tests in `surface::tests` covering Columns root vs. child column deduplication, Icons and List modes (including mode switching from deeper admin columns), non-admin hiding, coexistence and ordering with the stalled-mount notice, and persistence over failed loads.

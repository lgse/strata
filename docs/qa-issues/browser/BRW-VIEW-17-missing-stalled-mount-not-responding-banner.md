---
id: BRW-VIEW-17
title: "Stalled-mount 'Not responding. This list may be out of date.' banner is never rendered"
status: fixed
severity: P1
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/view-modes, browser/directory-monitoring]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: [BRW-SEL-04]
---

# BRW-VIEW-17: Stalled-mount "Not responding. This list may be out of date." banner is never rendered

## Summary

`strata-fs` already monitors mount responsiveness and emits a stalled state after 10 seconds without progress on hung NFS/SMB/SSHFS mounts. However, `strata-app` completely ignores `BrowserEvent::ColumnNotResponding` / `ColumnSnapshot.not_responding` and renders no status banner in Columns, Icons, or List, leaving users with zero visual feedback when a network mount hangs. *(Consolidates `BRW-SEL-04`.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-fs/src/app/browser/freshness/responsiveness.rs:83-94` computes and emits stalled-mount responsiveness events in `strata-fs`.
  - `crates/strata-app/src/events.rs:419-446` (`read_load`) does not match `BrowserEvent::ColumnNotRespondingChanged` / `ColumnNotResponding` and drops it in `_ => return false`.
  - Searching `crates/strata-app/src/` for `NotResponding`, `not_responding`, and `out of date` yields zero hits.

## Reproduction Steps

1. Mount a network share (NFS/SMB/SSHFS) or mock mount whose directory read/freshness probe stalls for > 10 seconds without answering.
2. Browse that directory in **Columns**, **Icons**, or **List** view.
3. Wait > 10 seconds for `strata-fs` to flag the column as not responding.
4. Observe that no `"Not responding. This list may be out of date."` banner appears above the listing (nor over a stuck initial load).

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/presentation.rs:170-176`, `src/ui/browser/columns/append.rs:142-143`, `src/ui/browser_modes/pane_shell.rs:133-134`, `src/ui/browser/events/listing.rs:394-396`, `src/ui/browser_modes/events.rs:219-221`): Columns, Icons, and List render a `role("status")` banner reading `"Not responding. This list may be out of date."` above the listing while preserving the last known entries underneath (or above a stuck first load), never over an error page, and automatically clear the banner as soon as the mount answers.
- **Actual**: The stalled-mount event is silently dropped in `strata-app` and no banner is ever displayed.

## Root Cause

- `crates/strata-app/src/events.rs:419-446`: `read_load()` omits the stalled-mount `BrowserEvent` variant, and `crates/strata-app/src/listing.rs` does not store `not_responding: bool` from `ColumnSnapshot` or events.
- `crates/strata-app/src/columns/` and `crates/strata-app/src/single/`: have no top-of-listing banner slot wired for stalled mounts.
- Reference in `main`: `src/ui/browser/presentation.rs:170-176`, `src/ui/browser/events/listing.rs:394-396`, `src/ui/browser_modes/events.rs:219-221`.

## Proposed Fix

- Add `not_responding: bool` to `listing::Column` (initialized from `ColumnSnapshot.not_responding` and updated via a `Change::NotResponding { depth, stalled }` dispatched from `events.rs`).
- Render a `role("status")` banner displaying `tr("Not responding. This list may be out of date.")` above the listing in Columns, Icons, and List whenever `column.not_responding()` is true and `!matches!(column.load(), Load::Failed(_))`.
- Port `main`'s `the_view_shows_the_not_responding_notice_in_every_mode` test to `strata-app` covering Columns, Icons, and List (including error-page exclusion and clearing when the mount recovers).

## Resolution

- Tracked `not_responding: bool` on `listing::Column` (initialized from `BrowserColumnSnapshot.not_responding` on add/replay/relocate, updated via `Change::NotResponding { depth, stalled }` dispatched from `BrowserEvent::ColumnNotResponding`, and cleared whenever `Load::Failed(_)` is active).
- Added a reusable semantic `surface::notice_banner` / `surface::notices` helper and mounted the `role("status")` `"Not responding. This list may be out of date."` warning banner above the listing in Columns (`header_band`), Icons, and List (`single::group`), localized across all 13 `data/locales/*.json` catalogs.
- Added unit and offscreen behavioral tests in `listing::tests`, `events::tests`, and `surface::tests` (including `the_view_shows_the_not_responding_notice_in_every_mode` and stuck-initial-load / failed-load exclusion coverage).

---
id: BRW-SEL-05
title: "Partial/truncated directory listing warning icon (LoadFinished { truncated: true }) is dropped and never shown"
status: fixed
severity: P1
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

# BRW-SEL-05: Partial/truncated directory listing warning icon (`LoadFinished { truncated: true }`) is dropped and never shown

## Summary

When a folder load stops early at the 250,000-entry cap or 10-second timeout, `strata-fs` emits `BrowserEvent::LoadFinished { depth, truncated: true }`. In `strata-next`, `events.rs` discards the `truncated` flag completely, and neither Columns column headers nor Icons/List pane headers render the partial-listing warning icon or its accessible description/tooltip.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/events.rs:439` matches `BrowserEvent::LoadFinished { depth, .. } => self.loaded(*depth, Load::Listed)`, ignoring `truncated`.
  - Searching `truncated` across `crates/strata-app/src/` returns zero hits in `events.rs`, `listing/`, `pane_header/`, or `columns/`.

## Reproduction Steps

1. Open a directory containing more than 250,000 entries (or synthesize `BrowserEvent::LoadFinished { depth: 0, truncated: true }` in a hosted test using a mock `FileSource` whose listing returns `truncated: true`).
2. Inspect the column header in Columns view and the pane header in Icons and List views once loading completes.
3. Observe no warning icon or partial-listing tooltip/accessible description appears.

## Expected vs Actual

- **Expected**: Matching `main`, the column header (Columns) and pane header (Icons and List) show a warning icon with tooltip and accessible description `"This directory has more entries than could be loaded; showing a partial listing."` while the shown listing is truncated, clearing when a subsequent reload finishes with `truncated: false`.
- **Actual**: The `truncated` flag is discarded on receipt and users have no indication that entries were omitted from the directory listing.

## Root Cause

- `crates/strata-app/src/events.rs:439` (`read_load`): `BrowserEvent::LoadFinished { depth, .. } => self.loaded(*depth, Load::Listed)` ignores the `truncated: bool` field emitted by `strata-fs`.
- `listing::Load` / `listing::Column` do not track a `truncated: bool` flag, and neither `crates/strata-app/src/pane_header/` nor `crates/strata-app/src/columns/` renders a partial-listing warning badge.
- Reference in `main`: `src/ui/browser/events.rs:79-81`, `src/ui/browser/columns/append/header.rs:51`, `src/ui/browser_modes/pane_shell.rs:196`.

## Proposed Fix

1. Track `truncated: bool` per column in `crates/strata-app/src/listing/` (e.g., `Load::Listed { truncated: bool }` or a field reset on `ColumnReloaded` / updated on `LoadFinished { depth, truncated }`) in `crates/strata-app/src/events.rs:434-439`.
2. Render the localized warning icon (`IconName::Warning`) with `.label(...)`/`.description(...)` and `.help(...)` set to `tr("This directory has more entries than could be loaded; showing a partial listing.")` in Columns headers and Icons/List `pane_header`.
3. Add a hosted test in `crates/strata-app` driving a mock `FileSource` that returns `truncated: true` and asserting the warning icon appears in Columns, Icons, and List and disappears after a non-truncated reload.

## Resolution

- Propagated `truncated: bool` from `BrowserEvent::LoadFinished` and `BrowserColumnSnapshot::truncated` through `crates/strata-app/src/events.rs` into `listing::Column` (clearing on `ColumnReloaded`, `LoadFailed`, and `LoadFinished { truncated: false }`, and preserving across view/tab switches via `events::replay`).
- Added a shared semantic `header::warning_icon` in `strata-components` (`IconName::Warning`, `look.icon_size.sm`, `look.kit.c.icon_accent`, accessible role/label/description, and hover `.help(...)` tooltip) and rendered it in Columns column headers (`ColumnSources::truncated` / `ColumnsLabels::truncated`) and Icons/List pane headers (`pane_header::bar`).
- Restored the localized partial-listing message across all 13 `data/locales/messages/*.json` catalogs and added unit and offscreen hosted tests covering Columns, Icons, List, view/tab switching, and non-truncated reloads.

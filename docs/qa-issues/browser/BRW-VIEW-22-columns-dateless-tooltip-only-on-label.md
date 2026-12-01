---
id: BRW-VIEW-22
title: "Columns row hover tooltip only covers the filename label when the modified date is unknown"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Rune Bug"
feature_nodes: [browser/view-modes/columns, browser/view-modes/entry-tooltips]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-22: Columns row hover tooltip only covers the filename label when the modified date is unknown

## Summary

In `main`, a Columns row's entry hover tooltip applies across the entire row — including its icon, size badge, and folder chevron — whether or not the entry has a known modified date. In `strata-next`, when `row_tooltip_in` returns `None` (no modified date available), `columns/badge.rs` attaches `.help_when_truncated(name)` exclusively to the filename `label` element rather than the full `content` row, so resting the pointer over the entry's icon, size chip, or chevron shows no tooltip for truncated filenames.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-components/src/columns/badge.rs:153-181` at `8c235cb5c`:
  - Lines 154–158: when `tooltip.is_none() && shows_tooltip(rcx)`, `.help_when_truncated(rcx.entry.name.to_owned())` is attached only to `label`.
  - Lines 179–181: `.help(...)` is attached to the whole `content` row only when `let Some(tip) = tooltip` (i.e. when a modified date is known).

## Reproduction Steps

1. In **Columns** view (`Ctrl+1`), open a directory containing an entry with a long truncated filename and no modified timestamp (e.g., virtual/special entry, remote entry without mtime, or synthetic test entry with `modified = None`).
2. Rest the pointer over the filename text: the full-name tooltip appears.
3. Move the pointer onto the entry's left file/folder icon, right size chip, or folder disclosure chevron and rest.
4. Observe that no tooltip appears outside the filename text box.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/columns/rows/widgets.rs:121-136`): `EntryTooltip` covers the entire Columns row (icon, filename, size badge, and chevron) consistently whether or not a modified date is present.
- **Actual**: When the modified date is absent, only the filename `label` carries `.help_when_truncated(...)`; hovering the icon, size chip, or chevron produces no tooltip.

## Root Cause

- `crates/strata-components/src/columns/badge.rs:153-181`: branches between attaching `.help(...)` on `content` (whole row) when `tooltip.is_some()` versus attaching `.help_when_truncated(...)` on `label` only when `tooltip.is_none()`.
- Reference in `main`: `src/ui/browser/columns/rows/widgets.rs:121-136`.

## Proposed Fix

- Measure whether the filename label truncates within the available row width (similar to `crates/strata-components/src/list_table/rows.rs:101-103`) or attach the truncation-gated help onto the entire `content` row in `crates/strata-components/src/columns/badge.rs:179` so the hover target is always the full row.
- Add a unit test in `crates/strata-components/src/columns/` verifying that hovering the icon or chevron of a truncated dateless entry triggers its tooltip.

## Resolution

Updated `crates/strata-components/src/columns/badge.rs` so `row_tooltip_in` falls back to the entry's full shown name when `ColumnSources::tooltip` returns `None` and the measured filename advance exceeds the available row label width (accounting for row insets, padding, leading icon, gaps, and folder disclosure chevron), attaching `.help(tooltip::wrappable(...))` to the entire `content` row rather than `.help_when_truncated(...)` on `label` alone. Added column drawn width and `rune::text::font_epoch()` to the row content memo version so resizes and font changes update truncation live, and added behavioral regression tests in `crates/strata-components/src/columns/tests/tooltip.rs`.

---
id: QA2-BRW-SEL-07
title: "Properties incomplete-size warning icon lacks a hover tooltip, and List column sort headers omit sort direction on Linux AT-SPI2"
status: fixed
severity: P3
area: browser
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [browser/properties/size, browser/view-modes/list, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-SEL-07: Properties incomplete-size warning icon lacks a hover tooltip, and List column sort headers omit sort direction on Linux AT-SPI2

## Summary

Two minor UX/accessibility gaps appear in Properties and List view:
1. In the Properties dialog, the yellow warning triangle next to `CONTAINS` for unreadable or partially counted folders (`warning_el`) sets an accessible `.label(message)` for screen readers but attaches no `.help(message)` tooltip, leaving sighted mouse users with an unexplained warning icon.
2. In List view, although `list_table/header.rs` sets `.sorted(...)` (which populates `accesskit::Node::set_sort_direction`), Rune's vendored `accesskit_atspi_common` never reads `sort_direction()` on Linux AT-SPI2 (only `accesskit_windows` reads it), and `head-*` buttons carry no accessible sort-direction description — so Linux screen readers (Orca) and AT-SPI2 tools see only `button#head-name role="button" name="Name"` with no indication of active sort column or Ascending/Descending direction.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live-retested on Rune `81d3d067` (`ver-brw-sel` session):
    - Opened Properties on `chmod 000` `unreadable-dir`, moved pointer onto `image#properties-1-warning role="image" name="Folder contents couldn't be read." (808,319 16x16)` and waited `1000 ms` — zero tooltip appeared.
    - Inspected List view column headers in `query: tree`: `button#head-name role="button" name="Name" (210,72 461x26)` exposes no sort direction.
  - Verified directly in source:
    - `crates/strata-app/src/properties/view.rs:271-284` (`warning_el`): sets `.label(message.to_owned())` with no `.help(...)`.
    - `crates/strata-components/src/list_table/header.rs:120-124`: calls `.sorted(sorted.map(|d| d == SortDir::Ascending))`, which calls `node.set_sort_direction(...)` in Rune `81d3d06` (`crates/rune/src/a11y/node.rs:311-314`).
    - Confirmed via grep across Rune `81d3d06` `vendor/`: only `vendor/accesskit_windows/src/node.rs:515` reads `self.node.sort_direction()`; `vendor/accesskit_atspi_common/` has zero references to `sort_direction()`.

## Reproduction Steps

1. **Properties warning tooltip**:
   - Create an unreadable folder (`chmod 000 unreadable-dir`).
   - Send:
     ```json
     {"select":{"entry":"unreadable-dir"}}
     {"key":"alt+Return"}
     {"wait":{"dialog":true}}
     {"sleep":300}
     {"move":{"role":"image","name":"Folder contents couldn't be read."}}
     {"sleep":1000}
     {"query":"tree"}
     ```
   - Observe no tooltip appears on hover.
2. **List column sort header a11y**:
   - Switch to List view (`{"key":"ctrl+3"}`) and run `{"query":"tree"}` (or inspect via AT-SPI2 / Orca).
   - Observe `button#head-name` reports only `name="Name"` with no sort-direction state or description.

## Expected vs Actual

- **Expected**:
  1. Hovering the Properties incomplete-size warning icon displays the warning explanation (`"Folder contents couldn't be read."`, etc.) as a tooltip for sighted mouse users.
  2. The actively sorted List column header exposes its sort direction (`Ascending` / `Descending`) to Linux AT-SPI2 screen readers (either via accessible description or AT-SPI2 `sort` object attribute).
- **Actual**:
  1. Hovering `image#properties-*-warning` shows no tooltip.
  2. On Linux AT-SPI2, `button#head-name` exposes no sort direction (`sort_direction()` is unmapped in `accesskit_atspi_common`, and no `.description(...)` fallback is set).

## Root Cause

- `crates/strata-app/src/properties/view.rs:271-284` (`warning_el`): icon-only warning element sets `.label(message.to_owned())` without `.help(message.to_owned())`.
- `crates/strata-components/src/list_table/header.rs:120-124`: relies solely on `El::sorted(...)` (`accesskit::Node::set_sort_direction`), which is ignored by `vendor/accesskit_atspi_common` on Linux (`Rune 81d3d06`) and not surfaced in accessible description or `query: tree`.

## Proposed Fix

1. In `crates/strata-app/src/properties/view.rs:271-284`, add `.help(message.to_owned())` to `warning_el` (this is an icon-only indicator without visible text, so a hover tooltip aligns with Strata's tooltip rules).
2. In `crates/strata-components/src/list_table/header.rs:120-125`, in addition to `.sorted(...)`, expose a localized `.description(...)` (e.g., `"Sorted ascending"` / `"Sorted descending"`) when `sorted.is_some()` so Linux AT-SPI2 / Orca users immediately hear which column is sorted and in which direction (and consider filing an upstream `accesskit`/`rune` follow-up to map `sort_direction()` in `accesskit_atspi_common`).
3. Add unit tests in `crates/strata-app/src/properties/tests.rs` (hovering `warning_el` shows tooltip) and `crates/strata-components/src/list_table/tests/` (sorted column header exposes accessible sort direction).

## Resolution

- Added `.help(message.to_owned())` to `warning_el` in `crates/strata-app/src/properties/view.rs` so hovering the incomplete-size warning icon in both Single and Selection Properties dialogs displays the warning explanation tooltip while preserving `role="image"`, `name=message`, and `description=None`.
- Added `sorted_ascending` and `sorted_descending` fields to `ListTableLabels` in `crates/strata-components/src/list_table/mod.rs`, wired localized `"Sorted ascending"` / `"Sorted descending"` strings from `crates/strata-app/src/list/columns.rs` across all 13 `data/locales/*.json` catalogs, and exposed them as `.description(...)` alongside `.sorted(...)` on the actively sorted column header button in `crates/strata-components/src/list_table/header.rs` (leaving unsorted headers with `description: None` and adding no hover tooltips).
- Added behavioral tests in `crates/strata-app/src/properties/tests.rs`, `crates/strata-components/src/list_table/tests/runtime.rs`, and `crates/strata-app/src/list/tests.rs`.

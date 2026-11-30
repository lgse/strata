---
id: APP-18
title: "F1 Shortcut Reference exposes empty accessible names for categories tablist and results table"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Accessibility Bug"
feature_nodes: [app/accessibility, app/shortcut-reference]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# APP-18: F1 Shortcut Reference exposes empty accessible names for categories tablist and results table

## Summary

The F1 Shortcut Reference passes empty strings (`String::new()`) for both `categories` (`role="tablist"`) and `results` (`role="table"`) in `shortcuts/data.rs`. As a result, both major interactive landmarks appear completely unnamed in AccessKit / AT-SPI2, and Tabbing from categories to the shortcut list announces an unnamed `table`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live on `ver-app` (Rune `81d3d067`): pressing `F1` and querying `tree` outputs:
    ```text
    tab-list#shortcuts-categories role="page tab list" (12,124 1176x44)
    table#shortcuts-results role="table" (12,168 1176x516)
    ```
    Neither node carries a `name="..."` attribute.
  - Source verified in `crates/strata-app/src/shortcuts/data.rs:112-123` (`categories: String::new()` at line 116, `results: String::new()` at line 118) and `crates/strata-components/src/footer/reference/view.rs:319-320,374-375`.
  - Note on repinned Rune `81d3d067`: Rune now includes `El::current(Current::...)` (`anomalyco/rune#2586`) and `El::role("scrollbar")` (`anomalyco/rune#2860`) for other a11y parity work, while this bug is purely Strata passing empty strings to `.label(...)` (Rune intentionally omits blank labels in `a11y/node.rs:280`).

## Reproduction Steps

1. Run via `qa-drive.sh`:
   ```json
   {"key":"F1"}
   {"query":"tree"}
   ```
2. Inspect `tab-list#shortcuts-categories` and `table#shortcuts-results` in the AccessKit tree output.
3. Observe both lack a `name="..."` attribute (and Tabbing from categories into the table yields `focus: table role="table" name=""`).

## Expected vs Actual

- **Expected** (`main` `src/ui/shortcut_footer/reference.rs`, `ReferenceLabels::default()` in `crates/strata-components/src/footer/reference/mod.rs:65,67`): The categories `tablist` is named `"Categories"` (localized) and the results `table` is named `"Shortcuts"` (localized).
- **Actual**: `shortcuts/data.rs:116,118` overrides both defaults with `String::new()`, leaving both landmarks unnamed in AT-SPI2 / AccessKit.

## Root Cause

- `crates/strata-app/src/shortcuts/data.rs:112-123`:
  ```rust
  ReferenceLabels {
      ...
      categories: String::new(),
      all: tr("All"),
      results: String::new(),
      ...
  }
  ```
- `crates/strata-components/src/footer/reference/view.rs:320,375` forwards those empty strings directly to `.label(...)`.

## Proposed Fix

- Populate `categories: tr("Categories")` and `results: tr("Shortcuts")` in `crates/strata-app/src/shortcuts/data.rs:116,118` (adding translations across locales if not already present).
- Add a unit test in `crates/strata-app/src/shortcuts/tests.rs` asserting non-empty localized accessible names on `shortcuts-categories` and `shortcuts-results`.

## Resolution

- Populated `ReferenceLabels::categories` with `tr("Categories")` and `ReferenceLabels::results` with `tr("Shortcuts")` in `crates/strata-app/src/shortcuts/data.rs` (both keys already exist across all 13 locale catalogs in `data/locales/`).
- Extended `crates/strata-app/src/shortcuts/data/tests.rs` to assert all `ReferenceLabels` fields are non-empty and free of uninterpolated placeholders, and added offscreen accessibility regression tests in `crates/strata-app/src/shortcuts/tests.rs` covering both English (including Tab navigation into categories and results) and localized (`fr`) accessible names on `shortcuts-categories` and `shortcuts-results`.

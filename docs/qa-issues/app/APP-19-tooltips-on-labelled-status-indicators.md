---
id: APP-19
title: "Tooltips attached to labelled status indicators violate Strata's tooltip rule"
status: fixed
severity: P3
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-19: Tooltips attached to labelled status indicators violate Strata's tooltip rule

## Summary

Two labelled status indicators in `strata-next` attach `.help(...)` tooltips — the Settings → Actions readiness indicator and the Search Palette partial-results indicator — violating Strata's accessibility tooltip rule (`lgse/strata#1359`), which restricts hover tooltips to icon-only buttons, collapsed sidebar rail rows, and file entry names. Both controls already expose their detail via `.description(...)` for assistive technology.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/actions/readiness.rs:172-182` attaches `.help(detail.clone())` at line 176 to `row().key("settings-action-readiness")` which already renders visible `text(label.clone())` and `.description(detail)` at line 181.
  - `crates/strata-components/src/search_palette/view.rs:622-628` attaches `.help(causes.to_owned())` at line 627 to `row().key("{key}-partial").role("note").label(...).description(causes.to_owned())`.

## Reproduction Steps

1. Open Settings (`Ctrl+,`) → **Actions** → **New action…** and hover over the labelled readiness status indicator (`settings-action-readiness`); observe a hover tooltip appears.
2. Open Search Palette (`Ctrl+K`) in a folder where partial-results warning appears (e.g., unreadable directory) and hover over the labelled partial-results note (`{key}-partial`); observe a hover tooltip appears.

## Expected vs Actual

- **Expected** (`main` `src/ui/accessibility.rs`, `lgse/strata#1359`): Hovering a labelled button, menu item, label, entry, breadcrumb, or status indicator shows no tooltip; extra context is conveyed via accessible description or inline text.
- **Actual**: Both `settings-action-readiness` and `{key}-partial` attach `.help(...)` and pop open hover tooltips over labelled text.

## Root Cause

- `crates/strata-app/src/settings_dialog/actions/readiness.rs:176`: `.help(detail.clone())` on a labelled row.
- `crates/strata-components/src/search_palette/view.rs:627`: `.help(causes.to_owned())` on a labelled `role("note")` indicator.

## Proposed Fix

- Remove `.help(detail.clone())` from `crates/strata-app/src/settings_dialog/actions/readiness.rs:176` (retaining `.description(detail)`).
- Remove `.help(causes.to_owned())` from `crates/strata-components/src/search_palette/view.rs:627` (retaining `.description(causes.to_owned())`).
- Add a regression test or extend `accessibility` tests verifying neither status indicator attaches a hover tooltip.

## Resolution

Removed `.help(detail.clone())` from the labelled `settings-action-readiness` row in `crates/strata-app/src/settings_dialog/actions/readiness.rs` and `.help(causes.to_owned())` from the labelled `{key}-partial` note in `crates/strata-components/src/search_palette/view.rs`, retaining their accessible `.label(...)` and `.description(...)` attributes for assistive technology. Added behavioral hover-tooltip and accessibility regression tests in `crates/strata-app/src/settings_dialog/actions/tests.rs` and `crates/strata-components/src/search_palette/tests.rs`.

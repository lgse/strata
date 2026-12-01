---
id: QA2-REM-06
title: "Expanded Requirements disclosure button keeps accessible name 'Requirements for <Name>' while visible label changes to 'Hide requirements'"
status: fixed
severity: P3
area: remote
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [remote/file-providers/integrations, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-REM-06: Expanded Requirements disclosure button keeps accessible name 'Requirements for <Name>' while visible label changes to 'Hide requirements'

## Summary

When a user expands a catalog card's **Requirements** disclosure row in Settings → Integrations, the visible button text changes from `"Requirements"` to `"Hide requirements"`, but its AccessKit accessible name stays `"Requirements for <Name>"`. Because the accessible name no longer contains the visible label text, voice-control tools and label-matching assistive technologies targeting `"Hide requirements"` fail to match the control (WCAG 2.5.3 Label in Name).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session on Settings → Integrations after clicking `{"click":{"role":"button","name":"Requirements for KDE Connect"}}`:
    - Visual render (`qa2-rem06-requirements.png`): bottom disclosure bar visibly reads `"Hide requirements"`.
    - Accessibility tree:
      ```text
      button#integration-kdeconnect-requirements role="button" name="Requirements for KDE Connect" description="Some requirements are missing." [focused] (312,716 402x38)
      group#integration-kdeconnect-requirements-details role="panel" (312,754 402x114)
      ```

## Reproduction Steps

1. Launch Strata, open Settings (`{"key":"ctrl+comma"}`), and click `Integrations` (`{"click":{"role":"button","name":"Integrations"}}`).
2. Expand a catalog card's requirements disclosure:
   ```json
   {"click":{"role":"button","name":"Requirements for KDE Connect"}}
   {"wait":250}
   {"query":"tree"}
   ```
3. Compare the visible button label in a screenshot (`"Hide requirements"`) with `button#integration-kdeconnect-requirements`'s `name` in the accessibility tree (`"Requirements for KDE Connect"`).

## Expected vs Actual

- **Expected**: The accessible name matches the visible label in both collapsed and expanded states—either updating the accessible name to `"Hide requirements for %{name}"` when `expanded == true`, or keeping the visible label as `"Requirements"` while relying on `.expanded(expanded)` and the chevron direction to convey state.
- **Actual**: When expanded, the visible text changes to `"Hide requirements"` while the accessible name stays `"Requirements for KDE Connect"`.

## Root Cause

- `crates/strata-app/src/settings_dialog/integrations/catalog.rs:307-311,344-347`:
  ```rust
  let title = tr(if expanded {
      "Hide requirements"
  } else {
      "Requirements"
  });
  ...
  let mut btn = heading
      .role("button")
      .label(rust_i18n::t!("Requirements for %{name}", name = name).into_owned())
      .expanded(expanded)
  ```
  The visible `text(title)` toggles based on `expanded` (with `.a11y_hidden()`), while `.label(...)` unconditionally formats `"Requirements for %{name}"`.

## Proposed Fix

1. In `crates/strata-app/src/settings_dialog/integrations/catalog.rs:344-347`, align the accessible name with the visible label:
   - Either set `.label(...)` to `rust_i18n::t!("Hide requirements for %{name}", name = name)` when `expanded` is `true` (adding the translation string across locales), **or**
   - Keep the visible button text `"Requirements"` in both states (relying on the `ChevronUp`/`ChevronDown` icon and `.expanded(expanded)` state, which matches standard disclosure-button ARIA/APG guidance).
2. Add an accessibility-tree check in `crates/strata-app/src/settings_dialog/integrations/tests.rs` asserting that the visible text and accessible name stay consistent when expanding and collapsing requirements.

## Resolution

- Updated `requirements_toggle` in `crates/strata-app/src/settings_dialog/integrations/catalog.rs` to set the AccessKit button name to `Hide requirements for %{name}` when expanded and `Requirements for %{name}` when collapsed, keeping it aligned with the visible label text (`Hide requirements` / `Requirements`).
- Added localized `"Hide requirements for %{name}"` entries across all 13 catalogs under `data/locales/messages/`.
- Added regression test `requirements_toggle_keeps_accessible_name_aligned_with_visible_label` in `crates/strata-app/src/settings_dialog/integrations/tests.rs` verifying collapsed, expanded, and re-collapsed states for both the visible text and AccessKit button name.

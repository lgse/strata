---
id: QA2-SET-11
title: "Custom Themes and Custom Actions row buttons have ambiguous generic accessible names without the item name"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "Accessibility Bug"
feature_nodes: [settings/themes, integration/custom-actions, app/accessibility]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: [QA2-INT-DSK-10]
---

# QA2-SET-11: Custom Themes and Custom Actions row buttons have ambiguous generic accessible names without the item name

## Summary

Per-row icon buttons and switches on Settings → Appearance (`Your themes`) and Settings → Actions expose identical generic accessible names (`"Edit"`, `"Delete"`, `"Enabled"`, `"Duplicate"`, `"Export…"`) with no theme or action name identifying which item they operate on. When multiple custom themes or custom actions exist, screen-reader users navigating by controls hear repeated identical generic labels (unlike Keyboard's `"Remove F2 from “Rename”"`, Integrations' `"Requirements for KDE Connect"`, or Exclusions' `"Remove exclusion build"`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree on Settings → Appearance with custom theme `"QA Custom"`:
    ```text
    group#settings-theme-custom-row-qa-custom role="panel" (312,5680 816x56)
      button#settings-theme-edit-qa-custom role="button" name="Edit" (1052,5694 28x28)
      button#settings-theme-delete-qa-custom role="button" name="Delete" (1086,5694 28x28)
    ```
  - Verified in `crates/strata-app/src/settings_dialog/actions/view.rs:159-165, 240-330` (and confirmed live in `qa2-int-dsk` / `QA2-INT-DSK-10`):
    ```text
    switch#settings-action-enabled-<id> role="toggle button" name="Enabled"
    button#settings-action-edit-<id> role="button" name="Edit"
    button#settings-action-duplicate-<id> role="button" name="Duplicate"
    button#settings-action-export-<id> role="button" name="Export…"
    button#settings-action-delete-<id> role="button" name="Delete"
    ```

## Reproduction Steps

1. Create two custom themes in `$XDG_CONFIG_HOME/strata/themes/` (or via `Add theme`) and/or two custom actions on Settings → Actions.
2. Open Settings (`Ctrl+,`), visit `Appearance settings` and `Actions`, and run `{"query":"tree"}`.
3. Observe every custom theme row's `Edit`/`Delete` buttons and every custom action row's `Enabled`/`Edit`/`Duplicate`/`Export…`/`Delete` controls share identical generic accessible names omitting the item name.

## Expected vs Actual

- **Expected**: Each per-row switch and icon button includes the target theme or action name in its accessible name (e.g., `"Edit “QA Custom”"`, `"Delete “QA Custom”"`, `"Enable “My Cmd”"`, `"Duplicate “My Cmd”"`, `"Export “My Cmd”"`), while tooltips can remain concise or match.
- **Actual**: Accessible names are hardcoded generic verbs (`"Edit"`, `"Delete"`, `"Enabled"`, `"Duplicate"`, `"Export…"`), making rows indistinguishable to assistive technology and automated role+name selectors.

## Root Cause

- `crates/strata-app/src/settings_dialog/theme_editor/view.rs:262-284, 320-322`: `card_icon_button()` sets `.label(spec.label.clone()).help(spec.label)` where `spec.label` is `tr("Edit")` or `tr("Delete")`, omitting `theme.name`.
- `crates/strata-app/src/settings_dialog/actions/view.rs:159-165`: `Switch::new(enabled).label(tr("Enabled"))` omits `action.name()`.
- `crates/strata-app/src/settings_dialog/actions/view.rs:240-282, 327-329`: `action_row_buttons()` / `row_icon_button()` sets `.label(spec.label.clone()).help(spec.label)` with generic `tr("Edit")` / `tr("Duplicate")` / `tr("Export…")` / `tr("Delete")`, omitting `spec.action_name`.

## Proposed Fix

1. Separate tooltip text (`.help(...)`) from contextual accessible name (`.label(...)`) in `CardButtonSpec` (`theme_editor/view.rs:262-322`) and `RowButtonSpec` (`actions/view.rs:240-329`), passing localized interpolated strings including the theme/action name (e.g., `t!("Edit %{name}", name = theme.name)` / `t!("Delete %{name}", name = theme.name)`).
2. Update `enabled_switch` (`actions/view.rs:159-165`) to include the action name in its `.label(...)` (e.g., `t!("Enable %{name}", name = name)`).
3. Add accessibility tests with 2+ custom themes and 2+ custom actions verifying every per-row switch and button has a unique accessible name containing its item's name.

## Resolution

- Separated tooltip text (`.help(...)`) from contextual accessible names (`.label(...)`) on custom theme row buttons (`crates/strata-app/src/settings_dialog/theme_editor/view.rs`) and custom action row buttons (`crates/strata-app/src/settings_dialog/actions/view.rs`), using localized interpolated messages (`"Edit %{name}"`, `"Delete %{name}"`, `"Duplicate %{name}"`, `"Export %{name}"`) while keeping concise tooltips (`"Edit"`, `"Delete"`, `"Duplicate"`, `"Export…"`).
- Updated custom action per-row enable switches (`crates/strata-app/src/settings_dialog/actions/view.rs`) to reuse the localized `"Enable %{name}"` accessible name (matching Integrations).
- Added translations for `"Delete %{name}"`, `"Duplicate %{name}"`, `"Edit %{name}"`, and `"Export %{name}"` across all 13 `data/locales/messages/*.json` catalogs.
- Added offscreen accessibility tests covering 2+ custom themes and 2+ custom actions verifying unique contextual accessible names, concise tooltips, and activation by accessible name.

---
id: QA2-SET-08
title: "Dependent sub-rows use a backwards left-pointing Return-key arrow (`↵`, `IconName::Enter`) instead of a right-pointing dependency arrow (`↳`)"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [settings/preferences, settings/themes]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-08: Dependent sub-rows use a backwards left-pointing Return-key arrow (`↵`, `IconName::Enter`) instead of a right-pointing dependency arrow (`↳`)

## Summary

Every indented dependent option row in Settings (such as `General → Include subfolders`, `Decoding backend`, `Appearance → Expanded scrollbar width`, `Background transparency`, `Raised surface transparency`, `Frosted glass`, and `Unfocused window multiplier`) draws `IconName::Enter` (`↵`), whose arrowhead points **left** away from the child option title instead of pointing **right** (`↳`, corner-down-right) toward the dependent option as in `main`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source` (also visually confirmed in Pass 2 screenshots `settings-appearance-mid.png`, `settings-appearance-bottom.png`, `settings-general-exclusions.png`)
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/controls.rs:289-295`:
    ```rust
    if spec.indented {
        title_line = title_line.child(
            icon(look.icon(IconName::Enter), look.icon_size.sm)
                .color(look.kit.alpha(c.icon_accent, 0.65))
                .a11y_hidden(),
        );
    }
    ```

## Reproduction Steps

1. Open Settings (`Ctrl+,`) and navigate to `General` (scroll to `Include subfolders` / `Decoding backend`) or `Appearance` (scroll to `Scrollbars` / `Transparency`).
2. Inspect the leading arrow icon next to each indented dependent row's title.
3. Observe it points left (`↵`, Enter/Return glyph) rather than right (`↳`, corner-down-right).

## Expected vs Actual

- **Expected**: Indented dependent sub-rows render a right-pointing sub-row dependency icon (`↳` / Lucide `corner-down-right`) pointing into the dependent option label, matching `main`.
- **Actual**: `build_row_copy()` renders `IconName::Enter` (`↵`, `corner-down-left`), pointing backwards away from the label.

## Root Cause

- `crates/strata-app/src/settings_dialog/controls.rs:289-295` (`build_row_copy`): hardcodes `IconName::Enter` (`corner-down-left`) for `spec.indented` rows because a right-pointing `CornerDownRight` (`SubRow`) variant was not added to `strata_kit::icons::IconName`.

## Proposed Fix

1. Add a `CornerDownRight` (or `SubRow`) icon variant backed by Lucide `corner-down-right` (`↳`) in `crates/strata-kit/src/icons.rs`.
2. Switch `crates/strata-app/src/settings_dialog/controls.rs:291` from `IconName::Enter` to the new right-pointing icon.
3. Visually verify indented rows on Settings → General and Settings → Appearance in dark and light themes.

## Resolution

- Added `IconName::CornerDownRight` (`corner_down_right`) to `crates/strata-kit/src/icons.rs`, mapped to the bundled Lucide `strata-corner-down-right` (`STRATA_CORNER_DOWN_RIGHT`) asset in `crates/strata-kit/src/icons/lucide/semantic.rs` with a matching right-pointing placeholder SVG.
- Switched `build_row_copy()` in `crates/strata-app/src/settings_dialog/controls.rs` from `IconName::Enter` to `IconName::CornerDownRight` so all indented dependent Settings sub-rows render the right-pointing dependency arrow (`↳`).
- Added unit and offscreen rendering tests in `crates/strata-kit/src/icons/tests.rs` and `crates/strata-app/src/settings_dialog/controls/tests.rs`.

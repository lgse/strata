---
id: SET-14
title: "Settings navigation icons and Default directory button accessible name diverge from `main`"
status: fixed
severity: P3
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/preferences, settings/diagnostics]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-14: Settings navigation icons and Default directory button accessible name diverge from `main`

## Summary

Five of the eight Settings sidebar navigation entries use different icons from `main` — notably causing `Integrations` (`Properties`) and `Diagnostics` (`Info`) to render visually ambiguous/indistinguishable icons in narrow icon-only rail mode (`640×480` / `480×400`), and `Appearance` uses `Eye` even though `IconName::Palette` already exists. In addition, the `Default directory` chooser button exposes its current path value (`"Home directory"` or `"~/..."`) as its accessible name instead of `"Default directory"`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree on Settings → General:
    ```text
    group#settings-search-row-default-directory role="panel" (312,3360 816x67)
      label role="label" name="Default directory" (330,3376 133x20)
      button#settings-default-dir-choose role="button" name="Home directory" description="Select default directory" (908,3382 133x24)
    ```
  - Verified in `crates/strata-app/src/settings_dialog/mod.rs:96-161`:
    - General: `IconName::Settings` (vs `Sliders` in `main`)
    - Appearance: `IconName::Eye` (vs `Palette` in `main`)
    - Integrations: `IconName::Properties` (vs `Blocks` in `main`)
    - Diagnostics: `IconName::Info` (vs `Stethoscope` in `main`)
    - About: `IconName::Help` (vs `Info` in `main`)

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"query":"tree"}
   ```
2. Inspect `button#settings-default-dir-choose` — its `name` is `"Home directory"` instead of `"Default directory"`.
3. Resize the window to `640×480` to trigger the icon-only navigation rail and visually inspect the icons for General, Appearance, Integrations, Diagnostics, and About.

## Expected vs Actual

- **Expected**:
  1. Settings navigation icons match `main`: `Sliders` (General), `Palette` (Appearance), `Play` (Actions), `Keyboard` (Keyboard), `Blocks` (Integrations), `Downloads` (Updates), `Stethoscope` (Diagnostics), `Info` (About) (`main`: `src/ui/settings/navigation.rs:24-81`, `lgse/strata#1735`).
  2. The Default directory chooser button has accessible name `"Default directory"` with the current path/hint in its description (`main`: `src/ui/settings/general.rs:600-605`, `lgse/strata#943`).
- **Actual**: Five navigation icons differ (making Integrations and Diagnostics ambiguous in compact rail mode), and `button#settings-default-dir-choose` has accessible name `"Home directory"` (or the abbreviated path).

## Root Cause

- `crates/strata-app/src/settings_dialog/mod.rs:96-161`: `NAVIGATION` maps General→`Settings`, Appearance→`Eye`, Integrations→`Properties`, Diagnostics→`Info`, About→`Help` because `Sliders`, `Blocks`, and `Stethoscope` are not yet registered in `crates/strata-kit/src/icons.rs` (`IconName`), and `IconName::Palette` was not used for Appearance.
- `crates/strata-app/src/settings_dialog/general_more.rs:345-349`: `Button::new(default_dir_label)` sets both the visible text and accessible name to `default_dir_label` without overriding `.label(tr("Default directory"))`.
- `main` reference: `src/ui/settings/navigation.rs:24-81`, `src/ui/settings/general.rs:600-605`.

## Proposed Fix

1. Register `Sliders`, `Blocks`, and `Stethoscope` (using `strata-stethoscope.svg` and bundled Lucide assets) in `crates/strata-kit/src/icons.rs` (`IconName`), and update `NAVIGATION` in `crates/strata-app/src/settings_dialog/mod.rs:96-161` to use `Sliders`, `Palette`, `Play`, `Keyboard`, `Blocks`, `Downloads`, `Stethoscope`, and `Info`.
2. In `crates/strata-app/src/settings_dialog/general_more.rs:345-349`, set `.label(tr("Default directory"))` on the chooser button and place `default_dir_label` (or `"Select default directory — <path>"`) in `.description(...)`.
3. Add a unit/a11y test checking the accessible name of `settings-default-dir-choose` and uniqueness of all 8 `NAVIGATION` icons.

## Resolution

- Registered `IconName::Sliders` (`strata-sliders-horizontal`) and `IconName::Stethoscope` (`strata-stethoscope`) in `crates/strata-kit/src/icons.rs` and `crates/strata-kit/src/icons/lucide/semantic.rs` (alongside the already-registered `IconName::Blocks` and `IconName::Palette`), and updated `NAVIGATION` in `crates/strata-app/src/settings_dialog/mod.rs` to match `main`: `Sliders`, `Palette`, `Play`, `Keyboard`, `Blocks`, `Downloads`, `Stethoscope`, and `Info`.
- Updated `button#settings-default-dir-choose` in `crates/strata-app/src/settings_dialog/general_more.rs` to expose accessible name `tr("Default directory")` and accessible description `default_dir_label` while preserving the visible button label and keeping tooltips off the labelled button.
- Added unit tests in `crates/strata-kit/src/icons/tests.rs`, `crates/strata-app/src/settings_dialog/tests.rs`, and `crates/strata-app/src/settings_dialog/general_more/tests.rs` covering icon resolution, wide/compact rail icon rendering, and Default directory button accessible name/description/visible label behavior.

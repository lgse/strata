---
id: BRW-VIEW-06
title: "Customize dialog's Clear button is always enabled, even for uncustomized items"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/folder-customization]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-06: Customize dialog's Clear button is always enabled, even for uncustomized items

## Summary

In `main`, the Customize Folder / Customize File dialog disables its **Clear** button whenever the item has neither a custom color nor a custom icon, enabling it as soon as a customization is chosen and disabling it again after clearing. In `strata-next`, **Clear** is unconditionally enabled at all times, even on freshly opened uncustomized items.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`): Right-clicked uncustomized folder `tall` → `Customize…` and queried `{"query":"tree"}`. AccessKit reported:
    ```text
    dialog#customize-1-dialog role="dialog" name="Customize Folder" description="tall" (360,192 480x376)
      button#customize-1-secondary role="button" name="Clear" (698,532 63x24)
      default-button#customize-1-primary role="button" name="Done" [focused] (769,532 55x24)
    ```
    Notice `button#customize-1-secondary` lacks `[disabled]`.
  - Source verified at `crates/strata-app/src/customize.rs:202-210`: `.secondary(tr("Clear"), clear)` is attached unconditionally without binding enabled state to `color.is_some() || icon.is_some()`.

## Reproduction Steps

1. Start Strata in any directory containing an uncustomized folder (e.g., `tall`).
2. Right-click `tall` (`{"click":{"entry":"tall"},"button":3}`) and click `{"role":"menu item","name":"Customize…"}`.
3. Inspect the **Clear** button (`{"query":"tree"}` or visually).
4. Observe that **Clear** is enabled and clickable even though no color or icon is set.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/customization.rs:71, 97, 155-158`): **Clear** starts disabled when `color.is_none() && icon.is_none()`, becomes enabled once any color or icon is selected, and disables again immediately when **Clear** is pressed.
- **Actual**: **Clear** is always enabled regardless of customization state.

## Root Cause

- `crates/strata-app/src/customize.rs:202-210` builds `StrataDialog` using `.secondary(tr("Clear"), clear)`, which has no enabled-state binding (unlike `.action(...)` + `.action_enabled(...)`).
- Reference in `main`: `src/ui/browser/customization.rs:71, 97, 155-158`.

## Proposed Fix

- Add `.secondary_enabled(bool)` to `StrataDialog` (or switch the Clear button in `crates/strata-app/src/customize.rs:206` to `.action("clear", tr("Clear"), clear).action_enabled("clear", color.is_some() || icon.is_some())` preserving button placement/styling).
- Add assertions in `crates/strata-app/src/customize/tests.rs` verifying **Clear** is disabled before picking a color/icon, enabled after picking, and disabled again after pressing **Clear**.

## Resolution

- Added `StrataDialog::secondary_enabled(bool)` in `crates/strata-components/src/dialog/action.rs` mirroring `primary_enabled`, excluding disabled secondary buttons from interaction, initial focus, and footer arrow navigation.
- Bound `.secondary_enabled(color.is_some() || icon.is_some())` in `crates/strata-app/src/customize.rs` while preserving the `customize-*-secondary` key and button styling.
- Added behavioral regression tests in `crates/strata-components/src/dialog/tests.rs` and `crates/strata-app/src/customize/tests.rs` covering disabled state, color/icon/emoji toggling, footer arrow skipping, and focus movement to **Done** when **Clear** disables itself.

---
id: QA2-INT-DSK-05
title: "Custom action icons `printer`, `scale`, `bug`, and `key` render wrong fallback glyphs outside Settings"
status: fixed
severity: P2
area: integration
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [integration/custom-actions]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-DSK-05: Custom action icons `printer`, `scale`, `bug`, and `key` render wrong fallback glyphs outside Settings

## Summary

When a custom action uses one of the bundled Lucide icons `printer`, `scale`, `bug`, or `key`, Settings → **Actions** and the icon picker display the correct Lucide icon, while the context menu, `"Run this action?"` confirmation dialog, Action Editor dialog header, and Jobs dashboard render an incorrect fallback glyph (`Play`, `Play`, `Warning`, or `Lock`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified in `crates/strata-app/src/custom_actions/icons.rs:6-31, 64-85`: `CHOICES` maps `("scale", "strata-scale", IconName::Play)`, `("bug", "strata-bug", IconName::Warning)`, `("key", "strata-key", IconName::Lock)`, and `("printer", "strata-printer", IconName::Play)`. `action_icon()` (lines `64-72`) returns only the coarse `IconName` fallback enum, whereas `action_icon_glyph()` (lines `74-85`) resolves the actual bundled Lucide asset via `look.icon_named(asset)`.
  - Reproduced live in QA session `ver-int-dsk` on Rune `81d3d067` (screenshots `ver-actions-printer-list.png` vs `ver-actions-printer-editor.png`) and Pass 2 (`ctx-menu-actions-submenu-dark.png`, `action-confirm-run-dark.png`): with `icon = "printer"` in `printer-mark/action.toml`, the Settings → Actions row and Edit dialog's icon picker render the printer icon, while the **Edit action** dialog header (as well as the context menu and confirmation dialog) renders the generic **Play** triangle.

## Reproduction Steps

1. Start Strata (`"$QA" ver-int-dsk start --bus`).
2. Create a custom action (`Printer Mark`) with `icon = "printer"` (or select `printer`, `scale`, `bug`, or `key` from **More icons** in Settings → **Actions** → **New action…**).
3. Inspect Settings → **Actions**: observe the printer glyph beside `Printer Mark`.
4. Click **Edit** on `Printer Mark` (and separately right-click a matching file → **Actions** submenu, or trigger **Run this action?** confirmation / Jobs dashboard).
5. Observe that the dialog header, context menu item, confirmation dialog, and Jobs row render a `Play` triangle (or `Warning` for `bug`, `Lock` for `key`) instead of the selected icon.

## Expected vs Actual

- **Expected**: Every surface showing a custom action (Settings list, Action Editor header, context menu, `"Run this action?"` confirmation dialog, and Jobs dashboard) renders the exact bundled Lucide SVG icon selected for the action.
- **Actual**: Only Settings → Actions and the icon picker call `action_icon_glyph()`; the other four surfaces call `action_icon()` (`IconName`), falling back to `Play` (`printer`, `scale`), `Warning` (`bug`), and `Lock` (`key`).

## Root Cause

- `crates/strata-app/src/custom_actions/icons.rs:19-23, 64-85`: `IconName` does not have variants for `Printer`, `Scale`, `Bug`, or `Key`, so `CHOICES` assigns approximate fallback `IconName`s (`Play`, `Warning`, `Lock`) for `action_icon()`, while `action_icon_glyph()` resolves the real SVG via `look.icon_named(asset)`.
- Four callers still pass `action_icon(...)` instead of `action_icon_glyph(...)` (or adding the missing `IconName` variants):
  - `crates/strata-app/src/custom_actions/menu.rs:149`
  - `crates/strata-app/src/custom_actions/dialog.rs:102`
  - `crates/strata-app/src/custom_actions/jobs.rs:206`
  - `crates/strata-app/src/settings_dialog/actions/editor_view.rs:112`

## Proposed Fix

- Either add the four missing variants (`Printer`, `Scale`, `Bug`, `Key`) to `strata_kit::icons::IconName` (mapping them directly to `strata-printer`, `strata-scale`, `strata-bug`, `strata-key` so all `IconName`-accepting builders like `MenuEntry::icon`, `StrataDialog::icon`, and `JobRow` render the true glyph automatically), OR update those builders and all four callers to accept `&'static rune::Icon` via `action_icon_glyph(look, slug)`.
- Add a unit test over `ACTION_ICON_SLUGS` asserting that every slug resolves to a distinct glyph whose `Icon::name` matches its expected `strata-<slug>` asset across both `action_icon` and `action_icon_glyph`.

## Resolution

- Added `IconName::Key`, `IconName::Printer`, and `IconName::Monitor` to `strata_kit::icons::IconName` and mapped them to `strata-key`, `strata-printer`, and `strata-monitor` in `crates/strata-kit/src/icons/lucide/semantic.rs` (`IconName::Bug`, `IconName::Scale`, `IconName::Code`, and `IconName::Globe` already existed and mapped to `strata-bug`, `strata-scale`, `strata-code-xml`, and `strata-globe`).
- Updated `crates/strata-app/src/custom_actions/icons.rs` so every slug in `ACTION_ICON_SLUGS` maps directly to its exact `IconName` (`scale`, `bug`, `key`, `printer`, plus `code-xml`, `globe`, and `monitor` which previously resolved to `strata-file-code`, `strata-network`, and `strata-folder`) and unified `action_icon_glyph` to delegate to `look.icon(action_icon(slug))`.
- Added unit and headless UI tests verifying all 24 `ACTION_ICON_SLUGS` resolve identically across `action_icon` and `action_icon_glyph` and render the exact Lucide glyph in the context menu, `"Run this action?"` confirmation dialog, Jobs dashboard, and Action Editor header.

---
id: BRW-VIEW-08
title: "Custom Color dialog omits the live-recolored header icon"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/folder-customization]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-08: Custom Color dialog omits the live-recolored header icon

## Summary

In `main`, the stacked **Custom Folder Color** / **Custom File Color** dialog renders the folder or file icon in its header and recolors it live as the user drags the saturation/value plane, hue slider, or edits the hex input before clicking **Apply**. In `strata-next`, `customize/custom.rs` builds the stacked `StrataDialog` with no header icon at all, depriving users of a live icon-tint preview while picking a color.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/customize/custom.rs:106-122` at `8c235cb5c`: `StrataDialog::new(...)` configures `.open(...)`, `.stacked(true)`, `.subtitle(...)`, `.child(picker().build(...))`, `.secondary(...)`, `.primary(...)`, and never calls `.icon(...)` or supplies any live-recolored icon preview element.

## Reproduction Steps

1. Right-click any folder or file and choose **Customize…**.
2. Click the **Custom color…** swatch button (`{"click":{"role":"button","name":"Custom color…"}}`).
3. Drag across the color picker plane or edit the hex color field.
4. Observe that the **Custom Folder Color** / **Custom File Color** dialog header shows only the title and subtitle with no live-recolored folder/file icon.

## Expected vs Actual

- **Expected** (`main` `src/ui/browser/customization/custom_color.rs:62-63, 103, 112-116`): The dialog header displays a folder/file icon tinted with the picker's current color, updating live as the user adjusts the color chooser before clicking **Apply**.
- **Actual**: No icon is rendered in the **Custom Folder Color** / **Custom File Color** dialog header.

## Root Cause

- `crates/strata-app/src/customize/custom.rs:106-121`: `StrataDialog` is constructed without any icon or custom tinted header glyph, and `StrataDialog` does not yet expose a tinted-icon header variant (also needed by `BRW-VIEW-07`).
- Reference in `main`: `src/ui/browser/customization/custom_color.rs:62-63, 103, 112-116`.

## Proposed Fix

- Add tinted-icon / custom header glyph support to `StrataDialog` (shared with `BRW-VIEW-07`) and pass the folder/file icon (or item's current custom glyph) tinted with `custom.picker.value()` in `crates/strata-app/src/customize/custom.rs:106-121` so the header icon updates live on drags and hex edits.
- Add an offscreen assertion in `crates/strata-app/src/customize/tests.rs` verifying the custom color dialog renders the live-tinted icon and updates its tint when the picker value changes.

## Resolution

- Wired `StrataDialog::entry_icon` in `crates/strata-app/src/customize/custom.rs` using `EntryIcon` with `EntryKind::Folder` / `crate::entry_icon::FOLDER` for folders and `EntryKind::File` / `crate::entry_icon::icon_for_name(&item.name)` for files (matching `main`'s `ColorBarItem::preview_icon`), tinted live from the color picker's current color (including valid hex edits before blur/Enter, falling back to `picker.value()` on incomplete/invalid hex input).
- Added behavioral regression test `custom_color_dialog_recolors_header_icon_live_for_folders_and_files` in `crates/strata-app/src/customize/tests.rs` verifying live header icon recoloring across saturation/value plane drags, hue slider drags, and hex edits for both Custom Folder Color and Custom File Color without persisting until **Apply**.

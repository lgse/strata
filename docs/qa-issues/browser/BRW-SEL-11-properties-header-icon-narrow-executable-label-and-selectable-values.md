---
id: BRW-SEL-11
title: "Properties visual/UX polish gaps: static header icon, no narrow Executable (+x) label, and non-selectable metadata values"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/properties, browser/properties/media, browser/properties/raw-metadata]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-SEL-11: Properties visual/UX polish gaps: static header icon, no narrow `Executable (+x)` label, and non-selectable metadata values

## Summary

Three minor UX/visual parity gaps remain in the Properties dialog relative to `main`:
1. The dialog header icon only selects from 4 hardcoded `IconName` variants (`Lock`, `Folder`, `Archive`, `File`), ignoring custom folder icons/colors (also tracked in `BRW-VIEW-07`) and MIME-specific file icons.
2. At narrow dialog widths, the execute permission checkbox always displays `"Allow executing file as a program (+x)"` instead of shortening to `"Executable (+x)"` while preserving the full accessible name.
3. Media and RAW metadata values are rendered as non-selectable `text(...)` labels, so users cannot select and copy values such as GPS coordinates, camera model, or codecs.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/properties.rs:351-364` (`entry_icon`): returns only `IconName::{Lock, Folder, Archive, File}` without consulting `entry_icon::icon_for_name` or `item_customizations`.
  - `crates/strata-app/src/properties/view.rs:320-326`: unconditionally passes `.label(tr("Allow executing file as a program (+x)"))` with no narrow-width compact fallback.
  - `crates/strata-app/src/properties/view.rs:233` (`DetailRow::build`) and `crates/strata-app/src/raw_details.rs:164` (`section_el`): use `text(...)` without `.selectable(true)`.

## Reproduction Steps

1. Apply a custom icon/color to a folder (via `Customize…`) or open Properties on an image/PDF/markdown file; observe the header displays only generic `Folder` or `File`.
2. Open Properties on a file in a narrow window (`320–360 px` wide); observe the execute checkbox keeps the full `"Allow executing file as a program (+x)"` string instead of shortening to `"Executable (+x)"`.
3. Open Properties on a media file (MP4/MKV) or RAW photo (CR2/NEF/DNG) and try to drag-select or copy a codec/GPS metadata value; observe text selection is not supported on the value labels.

## Expected vs Actual

- **Expected**: Matching `main`, the Properties header displays customized folder icons/colors and MIME-specific icons; narrow windows shorten the execute checkbox label to `"Executable (+x)"` while keeping the full accessible name; media and RAW metadata values are selectable for copying.
- **Actual**: Header uses 4 generic icons; execute checkbox never shortens; media and RAW metadata values cannot be text-selected.

## Root Cause

- `crates/strata-app/src/properties.rs:351-364` (`entry_icon`) and `crates/strata-app/src/properties/view.rs:43` (`StrataDialog::icon`): `StrataDialog` only accepts a single `IconName`, and `entry_icon` does not resolve custom folder icons/colors or MIME-specific icons.
- `crates/strata-app/src/properties/view.rs:320-326`: no width-responsive label swap for the executable checkbox.
- `crates/strata-app/src/properties/view.rs:233` and `crates/strata-app/src/raw_details.rs:164`: `text(...)` elements do not enable text selection.
- Reference in `main`: `src/ui/browser/properties.rs:423-436, 576-603`, `src/ui/browser/properties/media.rs:20`, `src/ui/raw_details.rs:104`.

## Proposed Fix

1. Resolve customized folder icon/color (coordinating with `BRW-VIEW-07`) and MIME-specific file icons in `properties/view.rs` header (allowing `StrataDialog` to accept a custom header icon `El` or tint).
2. Add narrow-width detection in `properties/view.rs` to switch the checkbox visual text to `tr("Executable (+x)")` while keeping `.label(tr("Allow executing file as a program (+x)"))` for screen readers.
3. Enable Rune selectable text on `DetailRow` and `raw_details::section_el` value labels so users can select and copy media/RAW metadata values.

## Resolution

- **Header icon**: Already resolved in PR #3167 (`d5038385c`), which wired `single_header_icon` through `entry_icon::entry_icon` (MIME/Catppuccin/locked/broken icons) and `path_customization` with `StrataDialog::entry_icon` and live `Part::customized` refresh.
- **Narrow `Executable (+x)` label**: Restored `"Executable (+x)"` across all 13 `data/locales/<locale>.json` catalogs and updated `crates/strata-app/src/properties/view.rs` (`use_compact_executable_label` in `permissions_section`) to shorten the visible checkbox label when the Properties dialog is constrained below its full width (or when the full label would overflow the body width) while keeping the full `"Allow executing file as a program (+x)"` accessible name.
- **Selectable media & RAW metadata values**: Enabled `.selectable(true).selection_color(kit.selection())` on media `DetailRow` value labels in `crates/strata-app/src/properties/view.rs` and on RAW metadata value labels in `crates/strata-app/src/raw_details.rs` (`section_el`), keeping general Properties rows non-selectable to match `main`.
- Added behavioral tests in `crates/strata-app/src/properties/tests.rs` and `crates/strata-app/src/raw_details/tests.rs`.

---
id: BRW-VIEW-07
title: "Customized icons and colors are not shown in Ctrl+K search results or the Properties dialog header"
status: fixed
severity: P2
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/folder-customization, browser/properties, browser/search]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: [BRW-SEL-11]
---

# BRW-VIEW-07: Customized icons and colors are not shown in Ctrl+K search results or the Properties dialog header

## Summary

In `main`, per-path folder/file colors, bundled icons, and emojis appear everywhere an item is shown — including Columns, List, Icons, sidebar, `Ctrl+K` search results, and the Properties dialog header. In `strata-next`, neither `Ctrl+K` search results nor the Properties dialog reads saved `item_color` / `item_icon` preferences or reacts to `Part::customized`, so both always render default uncolored icons. *(Consolidates `BRW-SEL-11` item #1.)*

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified at `8c235cb5c`:
  - `crates/strata-app/src/palette/search.rs:146-159`: `item()` only assigns `IconName::Folder`/`IconName::File` and `entry_icon::FOLDER`/`icon_for_name(&found.name)` and never queries `item_color` or `item_icon` from `shell::preferences(app)`.
  - `crates/strata-app/src/properties/view.rs:39-44`: `build_single()` passes plain `.icon(single.icon)` to `StrataDialog`, ignoring custom color, custom bundled icon, or emoji.
  - Neither `Palette` nor `Properties` implements `Part::customized`.

## Reproduction Steps

1. Right-click a folder or file (e.g., `tall`), choose **Customize…**, assign a custom color (e.g., red) and a custom bundled icon or emoji, and click **Done**.
2. Press `Ctrl+K` and search for `tall`.
3. Observe that `tall` appears in the search results with the default folder icon and default accent color.
4. Select `tall` and press `Alt+Return` (or right-click → **Properties**).
5. Observe that the Properties dialog header shows the default folder icon and color instead of the customized icon/emoji and tint.

## Expected vs Actual

- **Expected** (`main` `src/ui/search/results.rs:289-291`, `src/ui/browser/properties.rs:435`): Both `Ctrl+K` search result rows and the Properties dialog header display the item's saved custom color, bundled icon, or emoji, and refresh live if customized.
- **Actual**: Both `Ctrl+K` search results and the Properties dialog header ignore `[folder_colors]` and `[custom_icons]`.

## Root Cause

- `crates/strata-app/src/palette/search.rs:146-159`: `PaletteItem` construction does not consult `shell::preferences(app)` for `item_color` or `item_icon` (and `PaletteItem` lacks custom color/emoji glyph fields).
- `crates/strata-app/src/properties/view.rs:39-44`: `StrataDialog::icon(...)` accepts only a plain `IconName` without custom tint or emoji glyph support, and `properties::Single` does not capture custom color/icon state.
- Reference in `main`: `src/ui/search/results.rs:289-291` and `src/ui/browser/properties.rs:435`.

## Proposed Fix

- Extend `PaletteItem` (`strata-components::search_palette`) and `StrataDialog` header icon rendering (`strata-components::dialog`) to accept an `EntryGlyph` + optional `Color` override (reusing `strata_components::thumbnails::entry_glyph`).
- Populate custom glyph and color from `shell::preferences(app)` in `crates/strata-app/src/palette/search.rs` and `crates/strata-app/src/properties/view.rs`, and implement `Part::customized` to refresh open surfaces live.
- Add offscreen unit tests in `crates/strata-app/src/palette/tests.rs` and `crates/strata-app/src/properties/tests.rs`.

## Resolution

- Extended `PaletteItem` (`strata-components::search_palette`) with `glyph: Option<OwnedGlyph>` and `color: Option<Color>`, added `PaletteState::update_items` for live in-place refreshes, and switched palette row icon rendering to `thumbnails::entry_glyph` (preserving thumbnail suppression for custom glyphs and Catppuccin / File icon colors for default files).
- Added `EntryIcon` and `StrataDialog::entry_icon` (`strata-components::dialog`) backed by `thumbnails::entry_glyph` so the single-item Properties dialog header renders per-path custom colors, bundled icons, emojis, and file-type/Catppuccin icons (also resolving consolidated `BRW-SEL-11` item #1) while keeping multi-item Selection Properties on `IconName::Info`.
- Wired `path_customization` from `shell::preferences(app)` in `palette/search.rs`, `palette/jump.rs`, and `properties.rs`, and implemented live `Part::customized` refresh on both `Palette` (including `tab_shown`) and `Properties`.
- Added behavioral regression tests in `search_palette/tests.rs`, `dialog/tests.rs`, `palette/tests.rs`, and `properties/tests.rs`.

---
id: QA2-BRW-VIEW-02
title: "All four browser popovers (Appearance, Sort by, List Columns, Thumbnail size) overflow, jam rows, or clip controls at larger text sizes (24 px)"
status: fixed
severity: P1
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/view-modes/text-size, browser/view-modes/density, browser/view-modes/sorting, browser/view-modes/list/column-layout, browser/view-modes/thumbnail-size]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-VIEW-02: All four browser popovers (Appearance, Sort by, List Columns, Thumbnail size) overflow, jam rows, or clip controls at larger text sizes (`24 px`)

## Summary

At `text_size = 24 px` (mid-range of Strata's supported 8–48 px range) in a standard `1200×760` English-locale window, all four browser popovers — **Appearance**, **Sort by**, **List Columns**, and **Thumbnail size** — exhibit layout clipping, horizontal text bleed, vertically jammed fixed-height rows, or off-screen unreachable controls. *(Escalates Pass 1 `BRW-VIEW-13`.)* Note that repinning Rune to `81d3d067` (`r520` `anchor_with` fit) widened **List Columns** horizontally (`443.92 px`), eliminating its horizontal text truncation, but all four popovers remain broken vertically and/or horizontally.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live QA (`ver-brw-views` on Rune `81d3d067`, `1200×760`, `text_size = 24`):
    1. **Appearance** (`ver-qa2-brw-view-02-appearance-24px.png`): `appearance-popover [902.0, 48.0, 260.0, 703.0]` — fixed `260 px` width causes `Preview panel Spac`, `Frame Compact · 0 px`, `Content Compact · 4 p`, and `Group by file typ` to bleed past the right border; no vertical scroll container causes `appearance-customize-columns [910.0, 738.0, 244.0, 45.0]` to slice in half and `appearance-hidden [910.0, 785.0, 244.0, 45.0]` to land completely off-screen (`y = 785..830` > `760`) and unreachable.
    2. **Sort by** (`ver-qa2-brw-view-02-sort-24px.png`): `sort-menu [546.84, 100.0, 300.0, 416.0]` — fixed `w = 300.0` and unscaled `24.0 px` row height (`sort-field-*`, `sort-natural`, `sort-case-sensitive`, `sort-folders-first` all `h = 24.0`) jam 24 px text vertically: `Name`'s `✓` clips into the top focus ring, `Case-sensitive names` hits both left/right borders and collides with the separator, and `Folders first`'s `✓` sits on top of the separator line.
    3. **List Columns** (`ver-qa2-brw-view-02-list-columns-24px.png`): Rune `r520` widened `list-columns-menu-menu` to `443.92 px` (`[714.08, 96.0, 443.92, 327.0]`) so `"The Name column cannot be hidden"` and `"Reset to default columns"` no longer truncate horizontally, **but** rows `item2..item8` and `item10` remain fixed at `28.0 px` height (`h = 28.0`), jamming 24 px text vertically with near-zero row breathing room.
    4. **Thumbnail size** (`ver-qa2-brw-view-02-thumb-size-24px.png`): `icons-thumbnail-popover [946.0, 100.0, 244.0, 143.0]` — fixed `w = 220 + 2 * look.space.lg` causes `"64 px"` to overflow outside the right border and clips `"px"` off the `1200 px` window edge.

## Reproduction Steps

1. Launch Strata at `1200×760` (English locale).
2. Press `{"key":"ctrl+equal","repeat":11}` to set `text_size` to `24 px`.
3. In List view (`Ctrl+3`), click `{"role":"toggle button","name":"Appearance"}` — inspect right-edge bleed and off-screen `Hidden files`.
4. Dismiss (`Escape`) and click `{"role":"button","name":"Columns"}` — inspect jammed `28 px` row heights.
5. Switch to Columns (`Ctrl+1`) and click `{"role":"button","name":"Choose sort field"}` — inspect jammed `24 px` rows, clipped checkmarks, and border collisions.
6. Switch to Icons (`Ctrl+2`) and click `{"role":"button","name":"Thumbnail size"}` — inspect `"64 px"` overflowing outside the right popover and window edge.

## Expected vs Actual

- **Expected**: All four browser popovers scale widths (via `.min_w(...)` clamped to viewport width) and row heights with `text_size`, and wrap tall popovers (especially Appearance and Sort by) in a vertical scroll container when exceeding viewport height so every control remains legible and reachable across 8–48 px.
- **Actual**: Fixed widths and unscaled 24–28 px row heights clip/bleed text and jam rows across all four popovers, and Appearance pushes bottom controls (`Customize columns…`, `Hidden files`) off-screen with no scrollbar.

## Root Cause

- `crates/strata-app/src/appearance/popover.rs:178-196`: hardcodes `.w(260.0)` and places all sections directly inside a non-scrolling `col()`.
- `crates/strata-app/src/sort/menu.rs:130-134` (and row builder): hardcodes `.w(300.0)` and fixed `24.0 px` row height without scaling to `look.kit.ty.ui` line height.
- `crates/strata-components/src/list_table/menu.rs:129-139`: relies on `rune_kit::Menu` default fixed `28 px` item row height that does not scale with `text_size`.
- `crates/strata-app/src/pane_header/thumbnail_size.rs:138-140`: hardcodes `.w(220.0 + 2.0 * look.space.lg)` instead of `.min_w(...)` allowing the header row (`"Thumbnail size"` + `"64 px"`) to fit.

## Proposed Fix

- Replace fixed `.w(...)` with `.min_w(...)` clamped to viewport width (`popover::Plain` max width/height bounds) on Appearance, Sort by, and Thumbnail size popovers.
- Wrap `popover::Plain` content in a vertical scroll viewport when content height exceeds available viewport height (fixing Appearance's unreachable bottom controls at both large `text_size` and short windows like `420×320`).
- Derive Sort by and List Columns menu row heights from `typography::line_of(look.kit.ty.ui) + vertical_padding` instead of hardcoded `24.0` / `28.0` px.
- Add offscreen layout regression tests at `text_size = 24` and `48` verifying all four popovers stay within viewport bounds with zero clipped/off-screen controls and non-overlapping rows.

## Resolution

- Scaled `Kit::metrics.popup_row` in `strata-kit` (`crates/strata-kit/src/shape.rs`) from `typography::line_of(kit.ty.ui_compact)` for non-base text sizes (keeping built-in `28 px` at base `13 px` and syncing `radius.sm` overrides), so **List Columns** menu rows scale comfortably with `text_size`.
- Wrapped `Plain` popover bodies (`crates/strata-app/src/popover.rs`) in `rune_kit::scroll_bar` + `popover::fit_scroll`, lifted `min_width` onto the `anchored_fit` surface so narrow viewports clamp cleanly, and let plain wheel events scroll the popover body instead of swallowing them.
- Replaced fixed widths and zero-basis `.grow(1.0)` label rows on **Appearance** (`appearance/popover.rs`, `appearance/density.rs`), **Sort by** (`sort/menu.rs`), and **Thumbnail size** (`pane_header/thumbnail_size.rs`) with `min_width` + intrinsic-sizing truncating labels and `spacer()`, and derived **Sort by** row heights and checkmark icon sizes from `look.frame.control`, `typography::line_of(kit.ty.ui_medium)`, and `look.icon_size.md`.
- Added offscreen regression tests covering all four popovers across `text_size = 24` / `48` and `1200×760` / `420×320` viewports plus `strata-kit` `popup_row` scaling tests.

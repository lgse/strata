---
id: BRW-VIEW-11
title: "Icons and List vertical scrollbars default to 4 px at rest instead of 9 px trough / 7 px thumb"
status: wontfix
severity: P3
area: browser
source_pass: pass1
category: "Parity Gap"
feature_nodes: [browser/scrolling]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-VIEW-11: Icons and List vertical scrollbars default to 4 px at rest instead of 9 px trough / 7 px thumb

## Summary

In `main` (`lgse/strata#1484`), the vertical scrollbar in **Icons** and **List** listings was intentionally widened to a 9 px trough with a 7 px pill thumb (while keeping the shared 4 px scrollbar in Columns, sidebar, and previews). In `strata-next`, `strata-kit` defines dedicated `listing_width` and `listing_thumb_width` tokens, but defaults both to `4.0` px (`DEFAULT_BAR_WIDTH`), rendering narrower resting scrollbars than `main` (and narrower permanently whenever `scrollbar_expand_on_hover` is disabled).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-kit/src/slots/scroll.rs:44, 89-100` at `8c235cb5c`:
  - `const DEFAULT_BAR_WIDTH: f32 = 4.0;`
  - `listing_width()` returns `look.slots.scroll.listing_width.unwrap_or(DEFAULT_BAR_WIDTH)` (`4.0`)
  - `listing_thumb_width()` returns `look.slots.scroll.listing_thumb_width.unwrap_or(DEFAULT_BAR_WIDTH)` (`4.0`)
  - Meanwhile `crates/strata-desktop/src/settings/defaults.rs:67-68` defaults `scrollbar_expand_on_hover = true` and `scrollbar_hover_width = 8`.

## Reproduction Steps

1. Open a tall scrollable directory (`tall/` with 70 entries) in **List** (`Ctrl+3`) or **Icons** (`Ctrl+2`) view.
2. Observe the resting vertical scrollbar width on the right edge (4 px instead of `main`'s 9 px trough / 7 px thumb).
3. Disable **Expand scrollbars on hover** in Settings → Appearance → Scrollbars and observe that the Icons/List vertical scrollbar stays 4 px even on hover.

## Expected vs Actual

- **Expected** (`main` `src/style.css:2233-2265`, `lgse/strata#1484`): Icons and List vertical scrollbars default to a 9 px trough with a 7 px rounded thumb at rest (unless intentionally superseded by the new Rune scrollbar hover-expand design).
- **Actual**: Both `listing_width` and `listing_thumb_width` default to `4.0` px at rest, expanding to `8.0` px only while hovered (when `scrollbar_expand_on_hover = true`).

## Root Cause

- `crates/strata-kit/src/slots/scroll.rs:89-100`: `listing_width` and `listing_thumb_width` fall back to `DEFAULT_BAR_WIDTH` (`4.0`) instead of `9.0` / `7.0`.
- Reference in `main`: `src/style.css:2233-2265` (`lgse/strata#1484`).

## Proposed Fix

- Confirm product intent between `main`'s 9 px / 7 px resting Icons/List scrollbar (`lgse/strata#1484`) and `strata-next`'s 4 px resting + 8 px hover-expand model:
  - If keeping `main` parity, update `listing_width` / `listing_thumb_width` defaults in `crates/strata-kit/src/slots/scroll.rs:89-100` to `9.0` / `7.0` (or apply when `scrollbar_expand_on_hover` is off).
  - If the 4 px resting + 8 px hover-expand design intentionally supersedes `lgse/strata#1484`, document the intentional divergence in the feature map and keep the token overrides for theme authors.

## Resolution

- Closed as `wontfix` (intentional `strata-next` design superseding `lgse/strata#1484`): the repository owner explicitly replaced the 9 px / 7 px resting Icons and List vertical scrollbar defaults with a unified 4 pt resting width paired with configurable hover expansion across all scrollbars.
- Design history on `strata-next`:
  - `lgse/strata#2820` (`dbf2db74a`, *"feat(scroll): add configurable hover-expanded scrollbar width setting"*): intentionally changed `listing_width` and `listing_thumb_width` in `crates/strata-kit/src/slots/scroll.rs:44,89-100` from `9.0` / `7.0` to `DEFAULT_BAR_WIDTH` (`4.0`) to unify resting scrollbar widths across List, Icons, Columns, sidebar, previews, and Settings while keeping the `scroll.listing.width` and `scroll.listing.thumb_width` theme override tokens (`crates/strata-kit/src/slots/scroll.rs:220-225`) backward-compatible.
  - `lgse/strata#2826` (`9f1000750`, *"fix(scroll): trigger scrollbar hover expansion at expanded target width"*): sized the transparent scrollbar hit band in `crates/strata-components/src/scroll/bar/mod.rs:441-455` to `BarLook::expanded_thickness()` so moving near the viewport edge immediately expands the 4 px bar. `BarLook::expanded_thickness()` and `BarLook::active_widths()` (`crates/strata-components/src/scroll/bar/mod.rs:148-167`) never shrink bars whose resting width (e.g. via theme overrides) is already wider than `hover_thickness`.
  - `lgse/strata#2841` (`eb868431b`, *"feat(settings): default expand scrollbars on hover to enabled at 8 px"*): enabled `scrollbar_expand_on_hover = true` with `scrollbar_hover_width = 8` px by default (`crates/strata-desktop/src/settings/defaults.rs:67-68`, `crates/strata-desktop/src/settings/scrollbar_hover_width.rs:7`), pinned at startup for both `BarLook::app` and `BarLook::listing` in `crates/strata-app/src/settings/tests.rs:150-188`. Reverting `listing_width` to `9.0` would undo `#2820` and make the default 8 px hover expansion a no-op on Icons and List vertical scrollbars (`8.0 <= 9.0`).

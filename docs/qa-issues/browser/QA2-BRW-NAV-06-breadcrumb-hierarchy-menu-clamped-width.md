---
id: QA2-BRW-NAV-06
title: "Breadcrumb right-click hierarchy menu was clamped to 156 px width, truncating folder names to ~10 characters"
status: fixed-by-rune-repin
severity: P2
area: browser
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/navigation/location-bar]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "fixed-by-rune-repin"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-BRW-NAV-06: Breadcrumb right-click hierarchy menu was clamped to 156 px width, truncating folder names to ~10 characters

## Summary

On Rune `7a7ed14e`, right-clicking a breadcrumb opened a `rune_kit::Menu` clamped to `156 px` item width, end-truncating 31-character folder names down to ~10 characters despite `elide_middle(&crumb.label, CRUMB_CHARS)` (32 chars). Repinning Rune to `81d3d067` (specifically Rune commit `91072a17c`, `r520`) fixed `rune_kit::Menu`'s item intrinsic-width sizing, and the hierarchy menu now expands cleanly to fit all 32-character middle-elided folder names.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `fixed-by-rune-repin`
- **Evidence**:
  - Live `ver-brw-nav` run on repinned Rune `81d3d067` in the exact 10-level 31-char nested path (`lvl_01_aaaaaaaaaaaaaaaaaaaaaaaa` .. `lvl_10_jjjjjjjjjjjjjjjjjjjjjjjj`):
    ```text
    menu#location-menu-menu role="menu" (856,34 318x396)
      group#location-menu-scroll-area role="panel" (856,34 318x396)
            menu-item-check-box#location-menu-item0 role="check menu item" name="lvl_10_jjjjjjjjjjjjjjjjjjjjjjjj" [focused] (858,36 314x28)
            ...
            menu-item-check-box#location-menu-item13 role="check menu item" name="/" (858,400 314x28)
    ```
  - Rendered screenshot (`qa2-brw-nav-06-81d3d067.png`) visually verified: every 31-character folder name displays in full with zero truncation inside a `318×396` menu (`314×28` rows vs the broken `156×28` on `7a7ed14e`).
  - Upstream Rune fix commit: `91072a17c` (`refactor(kit,image,mermaid): deduplicate helpers and fix plain TextInput focus & anchor_with fit (r520)`) in `crates/rune-kit/src/overlays/menu/item.rs:232-234`.

## Reproduction Steps

1. Navigate into a deep nested path with 31-character folder names (`lvl_01_aaaaaaaaaaaaaaaaaaaaaaaa` .. `lvl_10_jjjjjjjjjjjjjjjjjjjjjjjj`).
2. Right-click the active breadcrumb label:
   ```bash
   "$QA" ver-brw-nav send '{"click":{"role":"label","name":"lvl_10_jjjjjjjjjjjjjjjjjjjjjjjj"},"button":3}'
   "$QA" ver-brw-nav send '{"query":"tree"}' | jq -r .result | grep "location-menu"
   ```
3. Verify `menu#location-menu-menu` widens to `318 px` (`314×28` items) with no truncation.

## Expected vs Actual

- **Expected**: The breadcrumb hierarchy menu widens to display up to 32-character middle-elided folder names cleanly without squeezing to 156 px.
- **Actual (at `8c235cb5c` + Rune `81d3d067`)**: **Fixed** — the menu widens naturally to `318 px` (`314×28` per item) and renders all folder names untruncated.

## Root Cause

- Before repin (Rune `7a7ed14e`): `rune_kit::MenuItem` placed `.grow(1.0)` on its content row (zero flex-basis), causing the menu surface to stay at its `min_width` (`160.0` → `156 px` inner items) instead of sizing to its intrinsic label width.
- Fixed in Rune `91072a17c` (`r520`, included in `81d3d067`): `crates/rune-kit/src/overlays/menu/item.rs:232-234` replaced `.grow(1.0)` with `.shrink().min_w(0.0)` so `MenuItem` contributes its intrinsic width to the menu while still shrinking when clamped to a narrow window.

## Proposed Fix

No Strata code fix is required once Rune is repinned to `81d3d067` (or any revision >= `91072a17c`). Add a regression assertion in `crates/strata-components/src/location_bar/` verifying a 30-char crumb's hierarchy menu item width exceeds `240 px`.

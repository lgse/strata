---
id: SET-11
title: "Settings → About page links are non-clickable plain text and the Strata logo tile is missing"
status: fixed
severity: P1
area: settings
source_pass: pass1
category: "Parity Gap"
feature_nodes: [settings/preferences, settings/themes/icons]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# SET-11: Settings → About page links are non-clickable plain text and the Strata logo tile is missing

## Summary

On Settings → About, all four link rows (`Website`, `Source code`, `Report an issue`, and `License` / `MIT`) are rendered as non-interactive plain text labels with no click handler, no `role("link")`, no keyboard activation, and no leading/external-link icons. In addition, the About identity card omits the theme-recolored Strata logo tile (`data/brand/strata-logo-white.svg`).

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `qa-agent.sh ver-set` Accessibility tree on Settings → About:
    ```text
    label role="label" name="Website" (330,445 55x20)
    label role="label" name="Source code" (330,497 86x20)
    label role="label" name="Report an issue" (330,549 117x20)
    label role="label" name="License" (330,601 55x20)
    ```
    None are `role="link"` or interactive buttons, and no logo tile element exists in `about_identity()`.
  - Verified in `crates/strata-app/src/settings_dialog/pages.rs:33-86` and `106-148`.

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh`:
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"About"}}
   {"query":"tree"}
   ```
2. Inspect the identity card (missing Strata logo tile) and attempt to click or activate `Website`, `Source code`, `Report an issue`, or `License` — all are static non-clickable labels.

## Expected vs Actual

- **Expected**:
  1. Each About link row (`Website`, `Source code`, `Report an issue`, `License`) is a focusable `role("link")` control with its leading icon (`Globe`, `Code`, `Bug`, `Scale`), detail (`MIT` for License), external-link icon, and click/Enter activation opening the URI via the desktop URI opener (`main`: `src/ui/settings/about.rs:10-108`, `lgse/strata#19`, `lgse/strata#849`).
  2. The About identity card renders the Strata logo (`data/brand/strata-logo-white.svg`) drawn in the active theme's text color inside a 1 px bordered surface tile that recolors live with theme changes (`lgse/strata#1673`).
- **Actual**: All four link rows are plain non-clickable `option_row(..., text(right))` labels, and the Strata logo tile is completely missing.

## Root Cause

- `crates/strata-app/src/settings_dialog/pages.rs:106-148` (`about_links_card`): renders each link via `option_row(ctx, RowSpec::new(id, label, ""), text(right)...)` with no `on_press_tx`, no `role("link")`, no `open_uri` call (despite `settings_dialog/updates/view.rs:523-544` already implementing a working `link_button` calling `open_uri`), and no icons.
- `crates/strata-app/src/settings_dialog/pages.rs:33-86` (`about_identity`): builds only text heading + subtitle + `Copy version info` button, omitting the themed Strata logo tile.
- `main` reference: `src/ui/settings/about.rs:10-108`.

## Proposed Fix

1. Replace the static `option_row` items in `about_links_card()` (`crates/strata-app/src/settings_dialog/pages.rs:106-148`) with focusable `role("link")` interactive rows (supporting pointer click and `Return`/`Space` via `buttons::on_return`), leading icons (`Globe`, `Code`, `Bug`, `Scale`), `MIT` detail on License, trailing external-link icon, and `on_press_tx` invoking the desktop URI opener (matching `updates/view.rs`).
2. Register the bundled Strata monochrome logo in `strata-kit` icons and render the 1 px bordered surface logo tile colored with `kit.c.text_base` in `about_identity()` (`pages.rs:33-86`).
3. Add tests verifying keyboard/pointer activation on all four About links and live logo tint updates when switching between light and dark themes.

## Resolution

- Registered Strata's monochrome brand mark (`crates/strata-kit/icons/own/strata-logo.svg`) and semantic icon names (`Globe`, `Code`, `Bug`, `Scale`, `StrataLogo`) in `strata-kit`, all tinted via `currentColor`.
- Rendered the 1 px bordered surface logo tile (`kit.c.layer_01` fill, `kit.c.border_base` border, `kit.c.text_base` logo tint) inside `about_identity()` so the brand mark recolors live across light/dark theme switches.
- Replaced the static `option_row` items in `about_links_card()` with focusable `role("link")` interactive rows supporting pointer click, `Return`, and `Space` via `buttons::on_return`, leading icons (`Globe`, `Code`, `Bug`, `Scale`), `MIT` detail on License, trailing external-link icon (`Open`), and `on_press_tx` invoking `updates::open_uri`.
- Added offscreen behavioral tests in `crates/strata-app/src/settings_dialog/pages/tests.rs` and icon catalog assertions in `crates/strata-kit/src/icons/tests.rs`.

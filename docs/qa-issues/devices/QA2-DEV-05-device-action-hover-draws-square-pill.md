---
id: QA2-DEV-05
title: "Hovering device Eject/Unmount or Lock/Unlock buttons draws a 20×20 square hover pill instead of brightening the icon cleanly"
status: fixed
severity: P2
area: devices
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [devices/volumes, devices/volumes/encrypted, devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-DEV-05: Hovering device Eject/Unmount or Lock/Unlock buttons draws a 20×20 square hover pill instead of brightening the icon cleanly

## Summary

Hovering a device row's inline Lock/Unlock or Eject/Unmount action button paints a 20×20 rounded-square background fill pill on top of the row highlight. This contradicts the shipped specification from `lgse/strata#2060` (`features/devices/volumes/index.md`), where hovering the action icon brightens only the icon glyph with no background pill while the row's highlight runs cleanly behind it to the row's right edge.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067`:
    - Moved pointer over the `Eject` button on `Unlocked Secret` (`{"move":{"role":"button","name":"Eject","within":{"sidebar":"Unlocked Secret"}}}`).
    - Visual inspection of 2× screenshot `hover-eject-81d3d067.png`: an unmistakable 20×20 rounded-square lighter hover pill paints behind the eject glyph on top of the row's background highlight.
  - Verified in source at `crates/strata-components/src/sidebar/rows.rs:453-474`: the glyph already applies `.group_opacity(0.75, 1.0)` for brightening, but line `473` wraps the button in `look.kit.interactive(btn)`, which attaches the standard opaque/tinted hover and pressed background fill pill.

## Reproduction Steps

1. Start a QA session with `--bus` and a fake `RemoteVolumeMonitor` providing a removable volume (`Unlocked Secret` or `USB Data`).
2. Move the pointer onto the row's `Eject` (or `Lock`/`Unlock`) button:
   ```json
   {"move":{"role":"button","name":"Eject","within":{"sidebar":"Unlocked Secret"}}}
   ```
3. Capture a 2× screenshot (`screenshot hover-eject.png --scale 2`) in dark and/or light theme (`{"env":{"theme":"light"}}`).
4. Inspect the Eject button area: a 20×20 rounded-square background pill appears behind the eject icon instead of a clean icon-only brightness change.

## Expected vs Actual

- **Expected**: Per `features/devices/volumes/index.md` (`lgse/strata#2060`), hovering the Eject/Unmount or Lock/Unlock icon brightens the icon cleanly (`opacity 0.75 -> 1.0`) with **no background pill**, while the enclosing row highlight runs seamlessly behind it to the row's right edge.
- **Actual**: `look.kit.interactive(btn)` paints a visible 20×20 rounded-square hover/press fill pill over the row highlight in both dark and light themes, on both selected and unselected rows.

## Root Cause

- `crates/strata-components/src/sidebar/rows.rs:451-474` (`device_actions`):
  - Lines `453-458` already implement the intended icon brightening via `.group_opacity(0.75, 1.0)` with `.hover_group()` on `btn` (`:467`).
  - Line `473` additionally calls `look.kit.interactive(btn)`, which injects `rune-kit`'s default `.hover(c.hover)` / `.pressed(c.pressed)` surface fill onto the 20×20 button box.

## Proposed Fix

1. In `crates/strata-components/src/sidebar/rows.rs:459-474`, replace `look.kit.interactive(btn)` with transparent hover/press background fills (keeping pointer cursor + `.hover_group()` + `.group_opacity(0.75, 1.0)` on the icon, and optionally subtle icon press opacity/scale feedback without a box fill), so the row highlight stays completely unbroken behind the icon.
2. When combining with `DEV-05` (making action buttons keyboard-focusable), ensure the focus ring is keyboard-only (`focus_ring(...)`) and never shows on pointer hover/click.
3. Add a component rendering/style test in `crates/strata-components/src/sidebar/` asserting device action buttons have no opaque hover background fill while still brightening their icon glyph on hover.

## Resolution

Removed `look.kit.interactive(btn)` from `device_action_button` in `crates/strata-components/src/sidebar/rows.rs` and added `.cursor(Cursor::Pointer)` so device action buttons stay transparent at rest, hover, press, and focus instead of painting a 20×20 rounded-square fill pill. Hovering or keyboard-focusing an action button brightens only its icon glyph (`0.75 -> 1.0` via `.hover_group()` + `.group_opacity(0.75, 1.0)`), leaves the enclosing device row highlight running seamlessly behind it, and preserves keyboard-only focus navigation and the inset focus ring. Added component regression coverage in `crates/strata-components/src/sidebar/tests.rs` (`device_action_buttons_brighten_glyph_without_background_pill_on_hover_press_and_focus`).

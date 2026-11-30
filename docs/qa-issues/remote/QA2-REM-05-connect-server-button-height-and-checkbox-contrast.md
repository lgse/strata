---
id: QA2-REM-05
title: "Connect to server dialog buttons have cramped fixed 24 px height at text_size=24 and dark-theme checkbox border has near-invisible contrast"
status: fixed
severity: P2
area: remote
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [browser/sidebar/connect-to-server, remote/file-providers/network-locations, app/dialogs]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-REM-05: Connect to server dialog buttons have cramped fixed 24 px height at text_size=24 and dark-theme checkbox border has near-invisible contrast

## Summary

Two visual/typography defects affect the **Connect to server** dialog (and `StrataDialog` / `rune_kit::Checkbox` surfaces generally):
1. At `text_size=24`, the `Cancel` and `Connect` footer buttons remain locked at a fixed `24 px` height while their scaled label font reaches ~24 px, jamming button glyphs flush against the top and bottom edges with zero vertical padding.
2. On the default dark theme, the unchecked `"Pin to sidebar"` checkbox outline uses `border_weak` (`border` at 54% alpha over `layer_01`), rendering with near-invisible contrast against the dialog surface.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session with `--pref text_size=24` (`qa2-rem05-connect-text24.png` and `qa2-rem04-connect-narrow.png`):
    ```text
    group#connect-server-1-address-frame role="panel" (356,398 488x44)
      text-input#connect-server-1-address role="text" name="Server address" (362,402 476x37)
    check-box#connect-server-1-pin role="check box" name="Pin to sidebar" (356,454 488x24)
    button#connect-server-1-secondary role="button" name="Cancel" [focused] (601,490 110x24)
    default-button#connect-server-1-primary role="button" name="Connect" (719,490 125x24)
    ```
  - While the address input scales cleanly to `44 px` tall (`look.frame.control`), both `Cancel` (`110×24`) and `Connect` (`125×24`) stay fixed at `24 px` tall, and the unchecked checkbox square in `qa2-rem05-connect-text24.png` barely separates from the dark dialog background.

## Reproduction Steps

1. Launch Strata with large text on the default dark theme:
   ```bash
   qa-agent.sh ver-rem start --pref text_size=24
   ```
2. Right-click `Network` in the sidebar and click `Connect to server…`:
   ```json
   {"click":{"role":"button","name":"Network"},"button":3}
   {"wait":250}
   {"click":{"role":"menu item","name":"Connect to server…"}}
   {"wait":300}
   {"query":"tree"}
   ```
3. Capture a screenshot and inspect the `Cancel`/`Connect` button heights and the unchecked `"Pin to sidebar"` checkbox border.

## Expected vs Actual

- **Expected**:
  1. Dialog footer buttons scale their height (and padding/min-height) proportionally with `text_size` so labels retain comfortable vertical padding at `text_size=24`.
  2. Unchecked checkboxes have clearly discernible border contrast against dark dialog backgrounds (`layer_01`).
- **Actual**:
  1. `Cancel` and `Connect` stay hard-locked to `h(24.0)` (`110×24` and `125×24`) at `text_size=24`, leaving glyphs touching the top/bottom button edges.
  2. The unchecked `"Pin to sidebar"` checkbox outline is barely discernible on dark themes.

## Root Cause

1. **Unscaled `rune_kit::Button` height**:
   - `crates/strata-components/src/dialog/action.rs:67-76`: `Action::button` builds footer buttons with `rune_kit::Button::new(...).variant(variant).build(&look.kit)` (defaulting to `ControlSize::Regular`).
   - `rune-kit` (`crates/rune-kit/src/controls/actions.rs:322-325,352`) sets `.h(m.height)` from `kit.button_metrics(ControlSize::Regular)` (fixed `24.0` pt by default).
   - `crates/strata-kit/src/density.rs:92-99,117-120` and `crates/strata-kit/src/typography.rs:74-109` scale `look.frame.control` (which grows to `44.0` at `text_size=24`) and `look.kit.ty`, **but never update `look.kit.metrics`** (in fact `crates/strata-kit/src/tokens.rs:282` ignores `metrics: _`), leaving every `rune_kit::Button` stuck at `24.0` pt tall regardless of `text_size`.
2. **Low-contrast unchecked `Checkbox` border**:
   - `crates/strata-app/src/connect_server/view.rs:155-162`: `pin_checkbox` uses `rune_kit::Checkbox::new(form.pin).build(&look.kit)`.
   - `rune-kit` (`crates/rune-kit/src/controls/checkbox.rs:74,83,87`) draws the unchecked rest border with `c.border_weak` at `1.0 px` over `Color::TRANSPARENT` (also with a fixed `16×16` box and hardcoded `.lh(24.0)` label line-height at line `104`).
   - `crates/strata-kit/src/theme/map.rs:91` sets `p.border_weak = a(border, 0.54)`, which reduces an already muted dark-theme border color to very low contrast over `layer_01`.

## Proposed Fix

1. **Scale `kit.metrics` with text scale in `strata-kit`**: In `crates/strata-kit/src/density.rs` (or `shape.rs::Look::apply_params`), populate `look.kit.metrics` (specifically `button` and `icon_button` heights/padding/icon sizes for `ControlSize::Regular` etc.) proportionally with `typography::factor(root)` (at least `line_of(kit.ty.ui_medium) + vertical_pad`) so all `rune_kit::Button` controls—including `StrataDialog` footer actions—scale cleanly at `text_size=24+`.
2. **Increase unchecked checkbox border contrast**: Either raise `p.border_weak` contrast in `crates/strata-kit/src/theme/map.rs:91` (and verify across dark/light themes) or style Strata's checkbox wrapper/metrics so unchecked checkboxes on `layer_01` meet visible UI-component contrast (≥ 3:1).
3. Add a layout test in `crates/strata-kit/src/density/tests.rs` (or `connect_server/tests.rs`) asserting that at `text_size=24` `Button` height exceeds `typography::line_of(look.kit.ty.ui_medium) + 8.0`.

## Resolution

- Scaled `look.kit.metrics.button` vertical breathing room smoothly above base text size (`regular.height > line_of(ui_medium) + 8.0` at `text_size=24+` while keeping `text_size=13`/`14` unchanged) and scaled `look.kit.metrics.icon_button` (with radius-override sync and `header::bar::control_size` matching scaled icon-button sizes so header actions do not double-scale).
- Derived `kit.c.border_weak` in `crates/strata-kit/src/theme/map.rs` via `control_border` so unchecked control outlines (including `rune_kit::Checkbox` rest borders) preserve authored theme borders when already readable and otherwise lift minimally toward `text` to guarantee WCAG >= 3:1 contrast over `layer_01` (`surface`) and `bg_base` across all bundled dark and light themes; moved `search_palette` row dividers from `border_weak` to `border_muted` so hairline rules stay subtle.
- Added behavioral and contrast tests in `crates/strata-kit/src/shape/tests.rs`, `crates/strata-kit/src/theme/map/tests.rs`, and `crates/strata-app/src/connect_server/tests.rs`.

---
id: QA2-SET-04
title: "Disabled dropdown rows (`Release channel`, `Decoding backend`, `Omarchy variant`) are double-dimmed to ~0.20 opacity, nearly invisible in both dark and light themes"
status: fixed
severity: P2
area: settings
source_pass: pass2
category: "UI/Visual Bug"
feature_nodes: [settings/preferences, app/updates/release-channels, settings/themes/omarchy]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-SET-04: Disabled dropdown rows (`Release channel`, `Decoding backend`, `Omarchy variant`) are double-dimmed to ~0.20 opacity, nearly invisible in both dark and light themes

## Summary

When a Settings row containing a `choice_menu` dropdown is disabled (such as `Updates → Release channel` when auto-updates are off, `General → Decoding backend`, or `Appearance → Omarchy variant`), both the outer option row AND the inner `choice_toggle_button` apply `.layer_opacity(0.45)`. Compounded on top of `c.surface_disabled`, `c.border_disabled`, and `c.text_muted`, the dropdown button drops to `~0.2025` effective opacity, making its label and border nearly invisible in both dark and light themes.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live` (reproduced live on Updates with `ver-set` and verified in source)
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/controls.rs:342-344, 363-365`: `inline_option_row()` and `stacked_option_row()` apply `if spec.disabled { line = line.layer_opacity(0.45); }` (and `updates/view.rs:160-162` applies `line = line.layer_opacity(0.45)` on managed `channel_row`).
  - `crates/strata-app/src/settings_dialog/controls.rs:448-449, 552-554`: `choice_toggle_button()` simultaneously uses `(c.surface_disabled, c.border_disabled, c.text_muted)` AND returns `toggle.layer_opacity(0.45)`.
  - `0.45 * 0.45 = 0.2025` effective opacity on top of already-muted disabled tokens (contrast with `Default sort → Unsorted`, where only `choice_toggle_button` is disabled and `"Ascending"` stays legible).

## Reproduction Steps

1. Launch Strata via `qa-drive.sh` or `qa-agent.sh` (with `check_for_updates = false`, the default):
   ```json
   {"key":"ctrl+comma"}
   {"wait":{"dialog":"Settings"}}
   {"click":{"role":"button","name":"Updates"}}
   ```
2. Take a screenshot of the Updates page in both dark (`Azure Glow`) and light (`Catppuccin Latte`) themes.
3. Observe the disabled `Release channel` (`"Stable v"`) dropdown control is barely visible against the card background.

## Expected vs Actual

- **Expected**: Disabled dropdown rows dim once (around `0.45–0.55` effective opacity) so the current disabled value (`"Stable"`, `"Automatic"`, etc.) and button border remain clearly legible in both dark and light themes.
- **Actual**: Both the row container and the `choice_toggle_button` apply `.layer_opacity(0.45)`, compounding to `~0.2025` opacity and making the disabled control nearly invisible.

## Root Cause

- `crates/strata-app/src/settings_dialog/controls.rs:342-344` (`inline_option_row`), `363-365` (`stacked_option_row`), and `crates/strata-app/src/settings_dialog/updates/view.rs:160-162` (`channel_row`): apply `.layer_opacity(0.45)` to the entire row (including its child control) when `disabled` is true.
- `crates/strata-app/src/settings_dialog/controls.rs:448-449, 552-554` (`choice_colors`, `choice_toggle_button`): applies a second `.layer_opacity(0.45)` directly to the toggle button in addition to switching to `c.surface_disabled`, `c.border_disabled`, and `c.text_muted`.

## Proposed Fix

1. Dim only once for disabled option rows: either apply `.layer_opacity(0.45)` only to the `copy` (title/description) column in `inline_option_row`/`stacked_option_row`/`channel_row` so each control renders its own disabled styling once, OR remove the redundant `.layer_opacity(0.45)` from `choice_toggle_button` when the row already dims it (keeping single-dim when a `choice_menu` is disabled standalone inside an enabled row, like `Default sort direction` under `Unsorted`).
2. Verify visually via dark and light screenshots of Updates (`Release channel`), General (`Decoding backend`, `Default sort direction`), and Appearance (`Omarchy variant`).

## Resolution

Applied `DISABLED_OPACITY` (`0.45`) only to the copy column (`build_row_copy` in `crates/strata-app/src/settings_dialog/controls.rs` and the managed `channel_row` branch in `crates/strata-app/src/settings_dialog/updates/view.rs`) instead of wrapping the entire disabled row container. Controls inside disabled rows (`choice_toggle_button`, `Switch`, `Slider`, and `NumberField`) now dim once through their own disabled styling, while standalone disabled controls inside enabled rows (such as `Default sort direction` under `Unsorted`) continue to dim once cleanly. Added regression tests in `crates/strata-app/src/settings_dialog/controls/tests.rs` verifying effective `layer_opacity` across inline/stacked/managed `Release channel`, `Decoding backend`, `Omarchy variant`, standalone `Default sort direction`, and disabled transparency rows.

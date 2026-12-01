---
id: BRW-NAV-21
title: "Rebound navigation jump bindings (`parent_folder`, `history_back`, `history_forward`, `home_folder`) ignore `Shift`"
status: fixed
severity: P3
area: browser
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [browser/navigation]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# BRW-NAV-21: Rebound navigation jump bindings (`parent_folder`, `history_back`, `history_forward`, `home_folder`) ignore `Shift`

## Summary

The browser navigation commands `history_back`, `history_forward`, `parent_folder`, and `home_folder` unconditionally match with `.ignoring(SHIFT)`. When a user rebinds one of them to a non-default chord (such as `parent_folder = ["<Control>e"]`), pressing the shifted variant (`Ctrl+Shift+E`) also fires `parent_folder`, conflicting with any separate `Ctrl+Shift+E` binding. This `main` bug (`lgse/strata#1885`) persists in `strata-next`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**: Verified in `crates/strata-app/src/commands/browser.rs:189-217`:
  - `HISTORY_BACK.in_map(Map::Default).ignoring(SHIFT)` (line `193`)
  - `HISTORY_FORWARD.in_map(Map::Default).ignoring(SHIFT)` (line `199`)
  - `PARENT_FOLDER.ignoring(SHIFT)` (line `205`)
  - `HOME_FOLDER.ignoring(SHIFT)` (line `216`)

## Reproduction Steps

1. In `$XDG_CONFIG_HOME/strata/settings.toml` under `[keymap.default]`, bind `parent_folder = ["<Control>e"]` (and bind another command to `<Control><Shift>e`, if desired).
2. Launch Strata inside a subfolder and press `Ctrl+Shift+E`.
3. Observe that `parent_folder` fires even though `Shift` was held and only `Ctrl+E` was bound.

## Expected vs Actual

- **Expected**: User-rebound navigation chords match exact modifiers so `Ctrl+Shift+E` does not falsely trigger `parent_folder = ["<Control>e"]`; ignoring `Shift` applies only to the default `Alt+Left`/`Right`/`Up`/`Home` bindings if needed for layout quirks (`lgse/strata#1885`).
- **Actual**: All four navigation commands unconditionally ignore `SHIFT`, causing rebound chords to steal their shifted counterparts.

## Root Cause

- `strata-next`: `crates/strata-app/src/commands/browser.rs:189-217` applies `.ignoring(SHIFT)` unconditionally to `HISTORY_BACK`, `HISTORY_FORWARD`, `PARENT_FOLDER`, and `HOME_FOLDER`, matching `main`'s `src/ui/window/keyboard/items.rs:473-485`.

## Proposed Fix

1. Only apply `.ignoring(SHIFT)` when matching the built-in default `Alt+Arrow`/`Alt+Home` bindings (or check whether the user overrode the command in `settings.toml` and match overridden bindings with exact modifiers).
2. Add a key-dispatch unit test binding `parent_folder = ["<Control>e"]` and asserting `Ctrl+Shift+E` does not trigger `parent-folder` while `Ctrl+E` does.

## Resolution

Added `Command::ignoring_defaults` / `Matcher::ignoring_defaults` in `crates/strata-desktop/src/keys/command.rs` and switched `HISTORY_BACK`, `HISTORY_FORWARD`, `PARENT_FOLDER`, and `HOME_FOLDER` in `crates/strata-app/src/commands/browser.rs` to `.ignoring_defaults(SHIFT)` so `Shift` tolerance applies only to their shipped `Alt+Arrow`/`Alt+Home` defaults while user-rebound chords match exact modifiers. Updated `crates/strata-desktop/src/keys/conflicts.rs` (`TOLERATED_ON_DEFAULTS`) so conflict checking matches the same rule and does not falsely flag shifted siblings of rebound navigation chords. Added regression tests in `crates/strata-desktop/src/keys/command/matcher/tests.rs`, `crates/strata-desktop/src/keys/conflicts/tests.rs`, and `crates/strata-app/src/commands/tests/nav_jumps.rs`.

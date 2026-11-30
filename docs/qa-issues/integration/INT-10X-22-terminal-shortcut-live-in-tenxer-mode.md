---
id: INT-10X-22
title: "Ctrl+Alt+T (TERMINAL) still opens a terminal in 10xer mode (lgse/strata#1317); Ctrl+Shift+K popover leak (#1245) is fixed in Rune"
status: fixed
severity: P2
area: integration
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [integration/10xer-mode]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# INT-10X-22: `Ctrl+Alt+T` (`TERMINAL`) still opens a terminal in 10xer mode (`lgse/strata#1317`); `Ctrl+Shift+K` popover leak (`#1245`) is fixed in Rune

## Summary

Of the two known `main` 10xer key-isolation gaps tracked under this ID, live and source verification against `strata-next` @ `8c235cb5c` shows a split verdict: (1) **`Ctrl+Alt+T` (`TERMINAL`, `lgse/strata#1317`) is still live in 10xer mode** because `window.rs:92` marks `TERMINAL` as `live in both` inside `default_only` and `terminal.rs:49-52` registers it at `Stage::FileCommands` without gating off `tenxer_mode`; (2) **`Ctrl+Shift+K` (`JUMP_TO_FOLDER`, `lgse/strata#1245`) from a non-menu popover is FIXED in Rune** because `commands/owners.rs:153-156` cuts all command stages while `Holds::Popover` is active.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - **Still present (`Ctrl+Alt+T` / `#1317`)**:
    - `crates/strata-desktop/src/keys/bindings/window.rs:92`: `TERMINAL: Command "terminal" = Binding::ctrl_alt(Key::t), live in both;` inside `default_only`.
    - `crates/strata-app/src/terminal.rs:46-55`: `Stage::FileCommands` binds `TERMINAL.ignoring(Modifiers::empty())` with no `.when(|app, _| !tenxer_mode)` guard (unlike `Stage::AfterYield` at line `54`, which calls `reaches_window_actions(app)` checking `!tenxer_mode`).
  - **Fixed/avoided in Rune (`Ctrl+Shift+K` from non-menu popover / `#1245`)**:
    - Live QA (`ver-int-10x`, `tenxer_mode = true`): clicked `Appearance` to open the Appearance popover (`Holds::Popover`) and sent `{"key":"ctrl+shift+k"}`; observed `dialog: None, field: None` (Jump to Folder did NOT open).
    - Source verified at `crates/strata-app/src/commands/owners.rs:153-156`: `if holds == Holds::Popover { return Reach::Cut; }` blocks every command stage (including `palette/mod.rs`'s `Stage::WindowCommands` and `Stage::DirectCommands`) while any popover is open.

## Reproduction Steps

1. Start `strata` with `tenxer_mode = true` in a local directory with a configured terminal emulator.
2. With focus in the file listing, press `Ctrl+Alt+T`.
3. Observe that a terminal emulator launches even though `TERMINAL` is declared under `default_only` and 10xer mode replaces it with `; t` (and hides the `Ctrl+Alt+T` hint in menus via `.no_tenxer_hint()` at `crates/strata-app/src/menus.rs:625`).

## Expected vs Actual

- **Expected**: Per `features/integration/10xer-mode/index.md` (`lgse/strata#1317`), decide and consistently enforce whether `Ctrl+Alt+T` should be suppressed in 10xer mode (consistent with `default_only` and `.no_tenxer_hint()`) or intentionally kept live in both maps and documented as such.
- **Actual**: `TERMINAL` is declared in `default_only` with `live in both`, suppressed at `Stage::AfterYield` in 10xer mode (`terminal.rs:53-54, 66-68`), yet still fires at `Stage::FileCommands` (`terminal.rs:49-52`) in 10xer mode.

## Root Cause

- `crates/strata-desktop/src/keys/bindings/window.rs:92`: `TERMINAL` is listed in `default_only` with `, live in both`.
- `crates/strata-app/src/terminal.rs:49-55`: `Stage::FileCommands` has no `!shell::preferences(app).tenxer_mode` guard, contradicting `reaches_window_actions` on line `67` and `.no_tenxer_hint()` in `crates/strata-app/src/menus.rs:625`.
- Reference `main`: `features/integration/10xer-mode/index.md` Known gaps (`lgse/strata#1317`; `#1245` is already prevented in Rune by `crates/strata-app/src/commands/owners.rs:153-156`).

## Proposed Fix

- Align with upstream `lgse/strata#1317`:
  - If `Ctrl+Alt+T` should be suppressed in 10xer mode: remove `, live in both` from `TERMINAL` in `crates/strata-desktop/src/keys/bindings/window.rs:92` and guard `Stage::FileCommands` in `crates/strata-app/src/terminal.rs:49-52` with `TERMINAL.in_map(Map::Default)` / `!shell::preferences(app).tenxer_mode`.
  - If `Ctrl+Alt+T` is intentionally live in both maps: remove the contradictory `!tenxer_mode` guard in `reaches_window_actions` (`terminal.rs:67`) and document it in F1 Shortcuts.
- Add a unit test covering `Ctrl+Alt+T` in 10xer mode once the `#1317` policy is confirmed.

## Resolution

- Removed `, live in both` from `TERMINAL` (`default_only`) in `crates/strata-desktop/src/keys/bindings/window.rs` and dropped `TERMINAL` from `TENXER_PASSES` in `crates/strata-desktop/src/keys/conflicts.rs`, matching `docs/10xer-mode.md` (which replaces `Ctrl+Alt+T` with `; t`), `.no_tenxer_hint()` in `menus.rs`, and the F1 shortcut reference. Note: the original `main` known gap for both `Ctrl+Alt+T` and `Ctrl+Shift+K` over non-menu popovers was recorded in `lgse/strata#1576` (the earlier `#1317` / `#1245` citations in this ticket's header pointed to unrelated upstream issues).
- Guarded `Stage::FileCommands` (alongside `Stage::AfterYield`) in `crates/strata-app/src/terminal.rs` with `TERMINAL.in_map(Map::Default)` and `!shell::preferences(app).tenxer_mode`, so `Ctrl+Alt+T` does not launch a terminal in 10xer mode while Default mode, 10xer `; t`, and context-menu terminal launches continue to work.
- Updated `docs/keyboard-shortcuts.md` and added headless regression tests covering `Ctrl+Alt+T` suppression in 10xer mode (`terminal::tests`), `Ctrl+Shift+K` remaining blocked over `Holds::Popover` (`tenxer::keys::tests`, confirming the `#1245`/`#1576` popover isolation fix), Settings Keyboard map filtering (`settings_dialog::keyboard::tests`), and `conflicts::no_path(TERMINAL, Map::Tenxer)` (`settings::keymap_edits::tests`).

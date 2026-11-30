---
id: APP-05
title: "Omarchy updates skip floating presentation launcher and managed-update buttons allow duplicate clicks"
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/updates/package-managed]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-05: Omarchy updates skip floating presentation launcher and managed-update buttons allow duplicate clicks

## Summary

On Omarchy package-managed installs, clicking **Open Omarchy Update** bypasses `omarchy-launch-floating-terminal-with-presentation omarchy-update` and always runs `omarchy update` in the default terminal emulator. Additionally, managed-update action buttons (**Open Omarchy Update** / **Open AUR Update**) remain enabled while the terminal spawns asynchronously, allowing rapid double-clicks to launch duplicate update terminals.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/updates/install.rs:187-209` (`launch_omarchy_update`) calls `Emulator::resolve()` directly with `&["omarchy", "update"]` without probing `omarchy-launch-floating-terminal-with-presentation`.
  - `crates/strata-app/src/settings_dialog/updates/view.rs:336-355` (`available_presentation`) never disables the action button while `install_command::spawn_reaped` is in flight.

## Reproduction Steps

1. On an Omarchy install (or with a stub `omarchy-launch-floating-terminal-with-presentation` binary on `PATH` and `UpdateMethod::Omarchy` active), open Settings → **Updates** with an available update.
2. Click **Open Omarchy Update**.
3. Observe that `omarchy-launch-floating-terminal-with-presentation` is never invoked; instead `omarchy update` runs in the resolved terminal.
4. Rapidly double-click **Open Omarchy Update** or **Open AUR Update** while spawning is in flight; observe multiple update terminals spawning.

## Expected vs Actual

- **Expected** (`main` `src/ui/settings/managed_update.rs:69-89`):
  1. Probe and launch `omarchy-launch-floating-terminal-with-presentation omarchy-update` first (so failure output stays visible), falling back to `omarchy update` in the configured terminal with a warning log only if absent or spawn fails.
  2. Disable the managed-update action button while the spawn task is in flight.
- **Actual**: Always invokes `Emulator::resolve()` with `omarchy update`, and leaves the button enabled during async spawn.

## Root Cause

- `crates/strata-app/src/settings_dialog/updates/install.rs:187-209` omitted the `omarchy-launch-floating-terminal-with-presentation` check from `main`'s `managed_update.rs:70-82`.
- `UpdatesState` / `UpdatePhase::Available` does not track an in-flight `launching_managed: bool` flag to disable the button in `updates/view.rs:336-355`.

## Proposed Fix

- In `crates/strata-app/src/settings_dialog/updates/install.rs:187-209`, probe `omarchy-launch-floating-terminal-with-presentation` first and execute it with `omarchy-update`, falling back to `Emulator::resolve().exec_command(&["omarchy", "update"])` with a `tracing::warn!` on failure.
- Track an in-flight spawning flag on `UpdatePhase::Available` (or `UpdatesState`) and disable the managed-update button in `updates/view.rs` until `set_managed_status` completes.
- Add unit tests for the stub-launcher preference, fallback path, and duplicate-click suppression.

## Resolution

- Added `omarchy_presentation_command` in `crates/strata-app/src/terminal/launcher.rs` and updated `spawn_omarchy_update_process` / `launch_omarchy_update` in `crates/strata-app/src/settings_dialog/updates/install.rs` (shared by Settings → **Updates** and the standalone Update Dialog) to probe and spawn `omarchy-launch-floating-terminal-with-presentation omarchy-update` first, falling back to `Emulator::resolve_with(...).exec_command(&["omarchy", "update"])` with `tracing::warn!` if absent or if spawning fails.
- Added `managed_launching: bool` to `UpdatePhase::Available` so Settings → **Updates** disables **Open Omarchy Update** / **Open AUR Update** and ignores duplicate activations while a managed launch is in flight until `set_managed_status` completes (matching the standalone Update Dialog's `managed_launching` guard).
- Added unit and offscreen tests in `crates/strata-app/src/terminal/tests.rs` and `crates/strata-app/src/settings_dialog/updates/tests.rs` covering floating-launcher preference, absent/failed-spawn fallback, UI invocation from both Settings and Update Dialog, and duplicate-click suppression.

---
id: DEV-16
title: "Failed first udiskie install leaves empty `~/.config/udiskie/` directory behind"
status: fixed
severity: P3
area: devices
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [devices/volumes/udiskie-unlock]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-16: Failed first udiskie install leaves empty `~/.config/udiskie/` directory behind

## Summary

If a first-time `udiskie` unlock integration install creates `~/.config/udiskie/` (`created_config_directory = true`) and then fails during file writes, state creation, or validation, the rollback handler restores file snapshots (`config.yml`, `config.json`, and install state) but never removes the newly created `~/.config/udiskie/` directory. An empty `~/.config/udiskie/` directory is left behind, and any later install/uninstall treats it as pre-existing.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-desktop/src/portal_setup/udiskie.rs:279-325` (`install_at`):
    - Line `279`: `let created_directory = create_directories(&yml, &state_directory)?;` records `created_directory = true` when `~/.config/udiskie/` did not exist before install.
    - Lines `307-323`: on `Err(error)`, the rollback loop restores `(&yml, &original_yml)`, `(&json, &original_json)`, and `(&state_path, &original_state)`, then returns `Err(error)` without removing `yml.parent()` when `created_directory` is `true` (nor removing `yml.parent()` if `back_up_original` at line `284` fails!).
  - Identical code to `main` (`crates/strata-desktop/src/portal_setup/udiskie.rs:285-338`, known gap `lgse/strata#2030`).

## Reproduction Steps

1. Start with a `HOME` / `XDG_CONFIG_HOME` where `$XDG_CONFIG_HOME/udiskie/` does not exist.
2. Trigger `install_at` (or `strata --install-udiskie-unlock`) under a condition where `create_directories` succeeds (creating `$XDG_CONFIG_HOME/udiskie/`) but a subsequent step inside `written` fails (for example, `state_directory` is read-only or `validate_managed` fails).
3. Inspect `$XDG_CONFIG_HOME/udiskie/` after `install_at` returns `Err(...)`.
4. Observe the empty `$XDG_CONFIG_HOME/udiskie/` directory remains on disk.

## Expected vs Actual

- **Expected**: When a first install creates `~/.config/udiskie/` and rolls back due to an error, rollback removes the empty `~/.config/udiskie/` directory it created (leaving the filesystem in its pre-install state).
- **Actual**: File snapshots are restored/removed, but the newly created empty `~/.config/udiskie/` directory is left behind, causing subsequent installs to record `created_config_directory = false` and never clean it up on uninstall.

## Root Cause

- `crates/strata-desktop/src/portal_setup/udiskie.rs:279-325`: `created_directory` is stored in `UdiskieInstallState` for uninstall, but is never consulted on rollback in `install_at` (neither when `back_up_original` fails at line `284` nor when `written` fails at lines `307-323`).
- Tracked on `main` under `lgse/strata#2030`.

## Proposed Fix

1. In `crates/strata-desktop/src/portal_setup/udiskie.rs:279-325`, on any error after `create_directories` succeeds (covering both `back_up_original` and `written`), after restoring file snapshots:
   ```rust
   if created_directory
       && let Some(parent) = yml.parent()
   {
       let _ = fs::remove_dir(parent);
   }
   ```
   (`fs::remove_dir` only removes an empty directory, safely preserving anything unexpected.)
2. Add a unit test in `crates/strata-desktop/src/portal_setup/udiskie/tests.rs` simulating a failure after `create_directories` on a fresh config dir and asserting that `$XDG_CONFIG_HOME/udiskie/` does not exist after rollback.

## Resolution

- Tracked newly created `udiskie` config and install state directories in `CreatedDirectories` inside `crates/strata-desktop/src/portal_setup/udiskie.rs`.
- Cleaned up newly created empty directories via `remove_empty_directory` (`fs::remove_dir`) on partial `create_directories` failures, `back_up_original` failures, and `written` rollback (also restoring any newly created original-config backup file before directory cleanup), while preserving pre-existing directories and non-empty directories.
- Added behavioral regression tests in `crates/strata-desktop/src/portal_setup/udiskie/tests.rs` covering first-install rollback cleanup (and subsequent install/uninstall directory tracking), pre-existing config directory preservation, partial `create_directories` failures, and newly created state directory cleanup.

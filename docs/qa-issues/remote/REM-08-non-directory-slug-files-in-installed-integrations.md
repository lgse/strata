---
id: REM-08
title: "Non-directory slug files in providers directory appear in INSTALLED with Enabled switch that fails 'not installed'"
status: fixed
severity: P2
area: remote
source_pass: pass1
category: "Main Bug (Still Present)"
feature_nodes: [remote/file-providers/integrations]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-08: Non-directory slug files in providers directory appear in INSTALLED with Enabled switch that fails 'not installed'

## Summary

Any regular file or symlink with a valid slug name under `$XDG_CONFIG_HOME/strata/providers/` is listed in Settings → Integrations under `INSTALLED` as `"Manually installed"` with an active `Enabled` switch. Toggling that switch fails with the contradictory inline error `"The change failed: <id>: not installed"` because `set_enabled` rejects non-directories and symlinks. This bug originated on `main` and remains unchanged in shared `strata-desktop`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-rem` session with regular file `$XDG_CONFIG_HOME/strata/providers/strayfile`:
    - Settings → Integrations renders `group#integration-strayfile` under `INSTALLED` with `label#integration-strayfile-origin name="Manually installed"` and `switch#integration-strayfile-enabled name="Enable strayfile"` set to `Enabled`.
    - Clicking `{"click":{"role":"toggle button","name":"Enable strayfile"}}` produces:
      ```text
      label#integration-strayfile-message role="label" name="The change failed: strayfile: not installed" (330,394 780x12)
      ```
    - *(Note: unlike `main`'s `REM-11`, `strata-next` keeps the switch visually at `Enabled` after the failure, while the contradictory row and error remain.)*

## Reproduction Steps

1. Create a plain regular file (or symlink) with a slug name in the providers directory:
   ```bash
   mkdir -p "$XDG_CONFIG_HOME/strata/providers"
   echo "not a directory" > "$XDG_CONFIG_HOME/strata/providers/strayfile"
   ```
2. Launch Strata, open Settings (`{"key":"ctrl+comma"}`), and select `Integrations` (`{"click":{"role":"button","name":"Integrations"}}`).
3. Observe `strayfile` listed under `INSTALLED` as `"Manually installed"` with an `Enabled` toggle switch.
4. Click the switch (`{"click":{"role":"toggle button","name":"Enable strayfile"}}`).

## Expected vs Actual

- **Expected**: Non-directory files and symlinks in `providers/` are either ignored by `manual_installations` (or surfaced distinctly without an Enable/Disable switch), never presenting an interactive `Enabled` toggle that fails with `"<id>: not installed"`.
- **Actual**: `strayfile` is listed in `INSTALLED` as `"Manually installed"` with `enabled: true`; toggling the switch displays `"The change failed: strayfile: not installed"`.

## Root Cause

- `crates/strata-desktop/src/services/integration_catalog.rs:502-539`: `manual_installations` iterates `fs::read_dir(root)` and filters only on `file_providers::slug(&id)` without checking `is_directory(&path)` (which rejects symlinks and regular files). Because `path.join("disabled").exists()` is `false` for a regular file, it reports `enabled: true`.
- `crates/strata-desktop/src/services/integration_catalog.rs:441-448`: `status()` likewise returns `Status::Manual` when `!is_directory(&directory)` for a colliding catalog slug.
- `crates/strata-desktop/src/services/integration_catalog.rs:479-488`: `set_enabled()` explicitly rejects symlinks and `!directory.is_dir()` with `Err(format!("{id}: not installed"))`.
- **Main reference**: Identical code at `crates/strata-desktop/src/services/integration_catalog.rs:449-470,487-507,510-547` on `main`.

## Proposed Fix

1. Decide between the two clean semantics in `crates/strata-desktop/src/services/integration_catalog.rs`:
   - **Option A (filter)**: Filter `manual_installations` with `is_directory(&path)` so only real provider directories appear as installed manual providers (and handle non-directory slug collisions cleanly in `status`/`install`).
   - **Option B (removable non-toggleable entry)**: Expose a boolean or kind on `Installation` / `Status` indicating whether the path is a valid provider directory, and omit/disable the `Enabled` switch in `crates/strata-app/src/settings_dialog/integrations/installed.rs` while keeping `Remove` (with confirmation) available so users can clean up stray entries.
2. Add unit tests in `crates/strata-desktop/src/services/integration_catalog/tests.rs` and UI tests in `crates/strata-app/src/settings_dialog/integrations/tests.rs` covering a regular file and a symlink with slug names under `providers/`.

## Resolution

Filtered non-directory entries and symlinks via `is_directory(&path)` in `integration_catalog::manual_installations` and `integration_catalog::status` (matching `set_enabled` and `file_providers::load`). Stray regular files and symlinks in `providers/` are no longer listed under `INSTALLED` with a broken `Enabled` switch; colliding catalog slugs remain `Status::NotInstalled` and fail cleanly in `install` with `"is not a folder"` or `"is a symbolic link"` without modifying symlink targets. Added unit and Settings UI regression tests in `crates/strata-desktop/src/services/integration_catalog/tests.rs` and `crates/strata-app/src/settings_dialog/integrations/tests.rs`.

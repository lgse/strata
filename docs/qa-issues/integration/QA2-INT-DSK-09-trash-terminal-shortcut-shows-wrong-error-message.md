---
id: QA2-INT-DSK-09
title: "`Ctrl+Alt+T` in Trash displays `\"This location is not a local folder\"` instead of `\"Terminal cannot be opened in Trash\"`"
status: fixed
severity: P3
area: integration
source_pass: pass2
category: "Rune Bug"
feature_nodes: [integration/open-with/terminal]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-DSK-09: `Ctrl+Alt+T` in Trash displays `"This location is not a local folder"` instead of `"Terminal cannot be opened in Trash"`

## Summary

Pressing `Ctrl+Alt+T` (**Open in Terminal**) while viewing `trash:///` displays the generic error `"This location is not a local folder"` instead of the dedicated message `"Terminal cannot be opened in Trash"`. In `terminal::launch_at`, `location.native_path()` is checked before `paths::is_trash(location)`, making the Trash-specific check unreachable dead code for `trash:///`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified in `crates/strata-app/src/terminal.rs:176-184`: lines `177-180` return early when `location.native_path()` is `None` (which is always `None` for `trash:///`) before reaching `if paths::is_trash(location)` at lines `181-184`.
  - Reproduced live in QA session `ver-int-dsk` on Rune `81d3d067`: navigated to `Trash` and pressed `ctrl+alt+t`, producing:
    ```text
    dialog#error-dialog role="dialog" name="Unable to open terminal" description="The operation could not be completed"
      label role="label" name="This location is not a local folder"
    ```

## Reproduction Steps

1. Start Strata (`"$QA" ver-int-dsk start --bus`).
2. Click **Trash** in the sidebar and wait for Trash to load, then press `Ctrl+Alt+T`:
   ```json
   {"click":{"role":"button","name":"Trash"}}
   {"wait":{"directory":"Trash"}}
   {"key":"ctrl+alt+t"}
   {"query":"tree"}
   ```
3. Inspect the error dialog body text.
4. Observe `"This location is not a local folder"` instead of `"Terminal cannot be opened in Trash"`.

## Expected vs Actual

- **Expected**: Per `features/integration/open-with/terminal.md`, invoking **Open in Terminal** (`Ctrl+Alt+T`) in Trash opens `"Unable to open terminal"` with body `"Terminal cannot be opened in Trash"`.
- **Actual**: Opens `"Unable to open terminal"` with body `"This location is not a local folder"`.

## Root Cause

- `crates/strata-app/src/terminal.rs:176-184`:
  ```rust
  pub(crate) fn launch_at(app: &mut App, location: &Location) {
      let Some(path) = location.native_path() else {
          failed(app, tr("This location is not a local folder"));
          return;
      };
      if paths::is_trash(location) {
          failed(app, tr("Terminal cannot be opened in Trash"));
          return;
      }
  ```
  Because `trash:///` is a virtual GVfs URI with `location.native_path() == None`, the first guard always triggers and the `paths::is_trash(location)` branch is never reached for `trash:///`.

## Proposed Fix

- Swap the two checks in `crates/strata-app/src/terminal.rs:176-184` so `if paths::is_trash(location)` runs **before** `let Some(path) = location.native_path() else { ... }` (this handles both `trash:///` and local `~/.local/share/Trash/files` paths).
- Add a unit test in `crates/strata-app/src/terminal/tests.rs` (or `terminal.rs`) calling `launch_at` with `Location::parse("trash:///")` and asserting the error dialog message equals `"Terminal cannot be opened in Trash"`.

## Resolution

- Reordered the guards in `terminal::launch_at` (`crates/strata-app/src/terminal.rs`) so `paths::is_trash(location)` is evaluated before `location.native_path()`. `trash:///` and trashed folders now report `"Terminal cannot be opened in Trash"` while other non-local locations (`recent:///`, `sftp://`, `smb://`) continue to report `"This location is not a local folder"`.
- Added regression tests in `crates/strata-app/src/terminal/tests.rs` covering `Ctrl+Alt+T` and `On::Place` across `trash:///`, a trashed folder, `recent:///`, `sftp://`, and `smb://`.

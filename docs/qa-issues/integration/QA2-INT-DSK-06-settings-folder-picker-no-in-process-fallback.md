---
id: QA2-INT-DSK-06
title: "Settings folder picker (`Import…`, `Export…`, `Default directory`) has no in-process fallback when desktop portal is absent"
status: fixed
severity: P2
area: integration
source_pass: pass2
category: "Parity Gap"
feature_nodes: [integration/custom-actions, integration/portal-file-chooser, settings/preferences]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: reproduced-live
upstream_rune_issues: []
consolidated_ids: []
---

# QA2-INT-DSK-06: Settings folder picker (`Import…`, `Export…`, `Default directory`) has no in-process fallback when desktop portal is absent

## Summary

Clicking **Import…** or **Export…** in Settings → **Actions**, or **Default directory** / **Global search exclusions → Browse…** in Settings → **General**, calls `org.freedesktop.portal.Desktop` directly over D-Bus with no in-process fallback. On minimal window managers or sessions without `xdg-desktop-portal` running, the action fails immediately with an error dialog exposing raw `GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown` internals.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Verified in `crates/strata-app/src/settings_dialog/folder_picker.rs:34-100`: `pick_folder` unconditionally calls `select_folder` → `call_open_folder` on `org.freedesktop.portal.Desktop` (`org.freedesktop.portal.FileChooser.OpenFile` with `directory: true`) and maps any D-Bus error straight to a user-visible error string via `dbus_error(error)` (line `86`).
  - Reproduced live in QA session `ver-int-dsk` (`--bus`, private session bus without `org.freedesktop.portal.Desktop`) on Rune `81d3d067`: clicking Settings → **Actions** → **Import…** immediately showed:
    ```text
    dialog#error-dialog role="dialog" name="Unable to import the action" description="The operation could not be completed"
      label role="label" name="GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown: The name org.freedesktop.portal.Desktop was not provided by any .service files"
    ```

## Reproduction Steps

1. Start Strata in an environment without `org.freedesktop.portal.Desktop` running (`"$QA" ver-int-dsk start --bus`).
2. Open Settings → **Actions** and click **Import…** (or **Export…** on an existing action, or Settings → **General** → **Default directory**):
   ```json
   {"key":"ctrl+comma"}
   {"click":{"role":"button","name":"Actions"}}
   {"click":{"role":"button","name":"Import…"}}
   {"query":"tree"}
   ```
3. Observe `dialog#error-dialog` displaying the raw `GDBus.Error:org.freedesktop.DBus.Error.ServiceUnknown` message.

## Expected vs Actual

- **Expected**: On `main`, `gtk::FileDialog::select_folder` automatically fell back to an in-process folder chooser whenever `org.freedesktop.portal.Desktop` was unavailable, so folder picking in Settings worked on minimal WM sessions and headless/private-bus environments without ever exposing raw GDBus errors.
- **Actual**: `settings_dialog/folder_picker.rs:61-100` depends exclusively on `org.freedesktop.portal.Desktop` and surfaces raw `GDBus.Error` strings whenever the portal service is absent or unreachable.

## Root Cause

- `crates/strata-app/src/settings_dialog/folder_picker.rs:34-100`: replaced `main`'s `gtk::FileDialog::select_folder` with a raw D-Bus call to `org.freedesktop.portal.Desktop` (`org.freedesktop.portal.FileChooser`) without wiring a fallback to Strata's own in-process floating folder chooser (`crates/strata-app/src/chooser/floating.rs`), even though Strata already ships an in-process folder chooser for **Move to…** / **Copy to…** / **Extract to…**.

## Proposed Fix

- Wire `settings_dialog/folder_picker.rs::pick_folder` to either use Strata's in-process floating folder chooser (`chooser::floating`) directly (matching how **Move to…** / **Copy to…** pick folders without circularly calling `org.freedesktop.portal.Desktop`, which may itself be Strata!) or fall back automatically to `chooser::floating` when `org.freedesktop.portal.Desktop` returns `ServiceUnknown` / `NameHasNoOwner` / connection errors.
- If any portal error path remains reachable, translate D-Bus failures into a friendly localized error message rather than exposing raw `GDBus.Error:...` text.
- Add a test exercising `pick_folder` with no session portal running, asserting the in-process folder chooser opens cleanly without an error dialog.

## Resolution

- Added `chooser::floating::pick_folder` to open Strata's in-process floating folder chooser for generic folder selection and deliver `Option<PathBuf>` back to the caller.
- Replaced the raw `org.freedesktop.portal.Desktop` D-Bus client in `crates/strata-app/src/settings_dialog/folder_picker.rs` with `chooser::floating::pick_folder` (using the active local folder or `$HOME` as the initial directory and localized `"Choose"` as the accept label), matching `Move to…`, `Copy to…`, `Extract to…`, and `Send to…` without circular portal calls or raw `GDBus.Error` dialogs.
- Routed Settings → Actions `Import…` and `Export…` (`crates/strata-app/src/settings_dialog/actions/mod.rs`) through `folder_picker::pick_folder_with_override` alongside Default directory and Global search exclusions → Browse….
- Added behavioral tests in `crates/strata-app/src/settings_dialog/folder_picker/tests.rs` covering all four Settings folder pickers and end-to-end accept/cancel through the real in-process chooser UI with no desktop portal running.

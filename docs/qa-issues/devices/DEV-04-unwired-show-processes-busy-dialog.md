---
id: DEV-04
title: "`gio::MountOperation::show-processes` busy-processes dialog is completely unwired"
status: fixed
severity: P1
area: devices
source_pass: pass1
category: "Parity Gap"
feature_nodes: [devices/volumes/release]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "reproduced-live"
upstream_rune_issues: []
consolidated_ids: []
---

# DEV-04: `gio::MountOperation::show-processes` busy-processes dialog is completely unwired

## Summary

When GVfs emits `show-processes` during a busy device unmount, eject, or network-share disconnect, `strata-next` never shows the busy-processes dialog even though `strata-components::mount_prompts` already implements `MountRequest::Processes` and `MountPrompts::on_end_process`. Instead, GLib immediately replies `G_MOUNT_OPERATION_UNHANDLED`, preventing users from viewing open-handle PIDs, ending blocking processes, or choosing "Unmount Anyway".

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `reproduced-live`
- **Evidence**:
  - Live `ver-dev` session on Rune `81d3d067`:
    - Clicked `Eject` on `Busy Proc Stick`, whose fake `RemoteVolumeMonitor` emitted `MountOpShowProcesses('...', 'Volume Busy Proc Stick is busy', [12345], ['Unmount Anyway', 'Cancel'])`.
    - Strata showed **no** busy-processes dialog and GLib immediately sent `MountOpReply2` (`G_MOUNT_OPERATION_UNHANDLED`), matching Pass 2's recorded `MountOpReply2(..., result=2)`.
  - Verified in source at `8c235cb5c`:
    - `crates/strata-app/src/mount_prompts/operation.rs:245-293` connects `ask-password`, `ask-question`, `show-unmount-progress`, and `aborted`, with zero `connect_show_processes` call.
    - `crates/strata-app/src/mount_prompts/view.rs:36-45` never calls `.on_end_process(...)`, and `translated_labels()` (`view.rs:48-81`) leaves `processes`, `pid`, and `end_process` untranslated (falling back to English defaults).

## Reproduction Steps

1. Start a QA session with `--bus` and `GVFS_MONITOR_DIR=/workspace/tests/qa/volume_monitors` (with `GIO_USE_VFS` and `GIO_USE_VOLUME_MONITOR` unset) and a fake `RemoteVolumeMonitor` that emits `MountOpShowProcesses` with PID `[12345]` and choices `["Unmount Anyway", "Cancel"]` upon `DriveEject` or `MountUnmount` (or disconnect a real GVfs SFTP share while a shell has its `cwd` inside `/run/user/$UID/gvfs/...`).
2. Click the `Eject` button on the busy volume:
   ```json
   {"click":{"role":"button","name":"Eject","within":{"sidebar":"Busy Proc Stick"}}}
   ```
3. Observe `vm.calls` / D-Bus traffic and open dialogs: no busy-processes dialog opens; GLib immediately replies `G_MOUNT_OPERATION_UNHANDLED` (`result=2`).

## Expected vs Actual

- **Expected**: GVfs's `show-processes` signal opens a modal dialog listing each holding process (name, PID, command line from `/proc/<pid>`), offering an **End process** action (`SIGTERM`) and GVfs's action choices (e.g., **Unmount Anyway** and **Cancel**, replying `Handled` with chosen index or `Aborted` cleanly via `FailedHandled`).
- **Actual**: `show-processes` is unconnected on `gio::MountOperation`, so GLib immediately answers `G_MOUNT_OPERATION_UNHANDLED` and no dialog is shown.

## Root Cause

- `crates/strata-app/src/mount_prompts/operation.rs:245-293` (`BoundOperation::new`): instantiates a bare `gio::MountOperation::new()` (replacing `main`'s `gtk::MountOperation` at `src/ui/window/device_release/overlay.rs:283-295` and `disconnect.rs:52-60`) and connects only four signals (`connect_ask_password`, `connect_ask_question`, `connect_unmount_progress`, `connect_aborted`), omitting `connect_show_processes`.
- `crates/strata-app/src/mount_prompts/view.rs:36-81`: constructs `MountPrompts::new(...)` without `.on_end_process(...)` and omits `processes`, `pid`, and `end_process` from `translated_labels()`.
- Meanwhile, the UI component already exists in `crates/strata-components/src/mount_prompts/view.rs:113,367-441` (`MountPrompts::processes`).

## Proposed Fix

1. In `crates/strata-app/src/mount_prompts/operation.rs`, add `connect_show_processes(&operation, later.clone(), Rc::clone(&pending))`:
   - Read process metadata (`comm`, `cmdline`) for each PID from `/proc/<pid>/` (off-thread or quick non-blocking read, handling vanished PIDs gracefully).
   - Map `choices` into `Vec<Choice>` (marking Cancel/Abort choices as rejecting) and enqueue `MountRequest::Processes(ProcessesRequest { message, processes, choices })`.
   - On `MountResponse::Choice(i)`, call `op.set_choice(i as i32); op.reply(gio::MountOperationResult::Handled);`. On `MountResponse::Abort`, reply `gio::MountOperationResult::Aborted`.
   - Handle repeated `show-processes` updates (as processes exit) by updating the active prompt in place rather than stacking duplicates.
2. In `crates/strata-app/src/mount_prompts/view.rs`:
   - Attach `.on_end_process(...)` sending `SIGTERM` (safely verifying PID > 0 and ignoring `ESRCH`) so ending a process lets GVfs re-emit `show-processes` with the updated list.
   - Translate `processes`, `pid`, and `end_process` in `translated_labels()`.
3. Add unit tests in `crates/strata-app/src/mount_prompts/operation/tests.rs` emitting `show-processes` on a `gio::MountOperation` and asserting choice reply, abort reply, and live process list refresh, plus a busy SFTP disconnect test.

## Resolution

- Connected `gio::MountOperation::show-processes` in `crates/strata-app/src/mount_prompts/operation/processes.rs` (wired from `BoundOperation::new` in `operation.rs`): extracts positive unique PIDs from GIO's `GArray<GPid>`, inspects `/proc/<pid>/comm` and `/proc/<pid>/cmdline` off-thread via `gio::spawn_blocking` with vanished/non-UTF-8/empty-cmdline fallbacks, maps choices via `question_choices`, updates active `Processes` prompts in place via `MountPromptState::update_processes` without stacking or replying prematurely, replies `Handled` with the chosen index or `Aborted` on dismissal/window close, and cancels/withdraws cleanly on `aborted` or operation finish/drop.
- Wired `MountPrompts::on_end_process` in `crates/strata-app/src/mount_prompts/view.rs` to validate `pid > 0` and `pid != self`, send `libc::SIGTERM`, ignore `ESRCH`, and warn on other errors.
- Added localized strings for `Programs using the volume`, `PID`, `End process`, and `Unknown process` across all 13 `data/locales/*.json` catalogs and wired them in `translated_labels()`.
- Added unit and offscreen tests in `crates/strata-components/src/mount_prompts/tests.rs` and `crates/strata-app/src/mount_prompts/operation/tests.rs`.

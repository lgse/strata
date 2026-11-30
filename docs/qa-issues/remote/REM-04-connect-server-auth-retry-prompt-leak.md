---
id: REM-04
title: "Connect-to-Server auth-retry prompts are not tracked in active_mount and leak on tab close or reset"
status: fixed
severity: P2
area: remote
source_pass: pass1
category: "Rune Bug"
feature_nodes: [remote/file-providers/network-locations]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: []
---

# REM-04: Connect-to-Server auth-retry prompts are not tracked in active_mount and leak on tab close or reset

## Summary

Mounts initiated from the **Connect to server** dialog clear `app.open_failed.active_mount` instead of storing an `ActiveMount` entry. Consequently, when authentication fails and `prompt_mount_retry` registers the retry prompt via `set_active_mount_retry_prompt`, the call is a silent no-op, leaving the window-scoped password retry dialog orphaned on screen if the tab closes, resets, or cancels the connect attempt.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - Verified directly in `crates/strata-app/src/open_failed/mounting.rs:92-112,304-333`, `crates/strata-app/src/open_failed.rs:55-70,114-163`, and `crates/strata-app/src/connect_server.rs:173-190` at `8c235cb5c`.

## Reproduction Steps

1. Open two tabs in Strata and open **Connect to server…** (right-click `Network` in sidebar → `Connect to server…`).
2. Enter an SFTP/SMB server URI that requires authentication and submit bad credentials on the initial prompt so GIO fails authentication and Strata opens the post-failure auth-retry password dialog (`prompt_mount_retry`).
3. While the retry password dialog is open, cancel the connect attempt (`connect_server::cancel_waiting`), trigger a navigation reset on that tab, or close that tab.
4. Observe whether the window-scoped `MountPromptsPart` password dialog is withdrawn.

## Expected vs Actual

- **Expected**: Closing the tab, navigating away/resetting, or cancelling the connect attempt cancels the mount cancellable and immediately withdraws any open auth-retry prompt via `withdraw_prompt(app, id)`.
- **Actual**: Because `app.open_failed.active_mount` is `None` for Connect-to-Server mounts, `set_active_mount_retry_prompt` silently drops the `prompt_id`, `withdraw_prompt` is never called, and the orphaned password dialog remains on screen (submitting it afterward silently does nothing because `mount.still_current(app)` is false).

## Root Cause

- `crates/strata-app/src/open_failed/mounting.rs:95-101`:
  ```rust
  let cancellable = match &connect_attempt {
      Some((_, cancellable)) => {
          super::cancel_active_mount(app);
          cancellable.clone()
      }
      None => super::replace_active_mount(app),
  };
  ```
  When `connect_attempt` is `Some`, `super::cancel_active_mount(app)` sets `app.open_failed.active_mount = None` and never installs `ActiveMount { cancellable, retry_prompt: None }`.
- `crates/strata-app/src/open_failed/mounting.rs:332` calls `super::set_active_mount_retry_prompt(app, &cancellable, prompt_id)`.
- `crates/strata-app/src/open_failed.rs:144-155`: `set_active_mount_retry_prompt` checks `if let Some(active) = app.open_failed.active_mount.as_mut() && &active.cancellable == cancellable`, which is always false when `active_mount` is `None`.
- `crates/strata-app/src/connect_server.rs:173-190`: `cancel_waiting` cancels its own `cancellable` directly without calling `open_failed::cancel_active_mount(app)` to withdraw any attached retry prompt.
- **Main reference**: `src/ui/browser/location/mounting.rs:278-289,489-506`.

## Proposed Fix

1. Add a helper `open_failed::track_active_mount(app: &mut App, cancellable: gio::Cancellable)` in `crates/strata-app/src/open_failed.rs` that calls `cancel_active_mount(app)` and stores `ActiveMount { cancellable, retry_prompt: None }`, and call it in the `Some((_, cancellable))` arm of `open_failed/mounting.rs:95-101`.
2. In `crates/strata-app/src/connect_server.rs:173-190` (`cancel_waiting`), call `open_failed::cancel_active_mount(app)` (or clear/withdraw the active mount matching `cancellable`) so cancelling the Connect-to-Server dialog also withdraws any open retry prompt.
3. Add an offscreen unit test in `crates/strata-app/src/open_failed/tests.rs` (mirroring `navigating_away_cancels_in_flight_non_connect_mount_and_withdraws_prompt`) for a Connect-to-Server auth-retry prompt withdrawn on tab drop, navigation reset, and `cancel_waiting`.

## Resolution

- Added `open_failed::track_active_mount` and `open_failed::cancel_active_mount_if_same` in `crates/strata-app/src/open_failed.rs`, and registered Connect-to-Server mounts via `track_active_mount` in `crates/strata-app/src/open_failed/mounting.rs` so auth-retry prompts are tracked and cleared across mount completion, cancellation, navigation resets, and tab drop.
- Updated `connect_server::cancel_waiting` and `connect_server::fail_pending` in `crates/strata-app/src/connect_server.rs` to cancel and withdraw any matching active mount retry prompt.
- Added offscreen behavioral tests in `crates/strata-app/src/open_failed/tests.rs` covering `connect_server::cancel_waiting`, navigation reset, active tab close, parked tab close, and non-interference with another tab's active prompt.

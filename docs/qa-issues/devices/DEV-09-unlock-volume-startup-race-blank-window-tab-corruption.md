---
id: DEV-09
title: "`strata --unlock-volume` startup race can leave the window blank and corrupt saved tabs"
status: fixed
severity: P1
area: devices
source_pass: pass1
category: "Rune Bug"
feature_nodes: [devices/volumes/udiskie-unlock, browser/tabs/session-restore]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: "verified-in-source"
upstream_rune_issues: []
consolidated_ids: [BRW-NAV-07]
---

# DEV-09: `strata --unlock-volume` startup race can leave the window blank and corrupt saved tabs

## Summary

Launching `strata --unlock-volume DEVICE` runs `tabs::session::queue_present_start(self)` concurrently with `unlock_argument::begin(self, target)`. Unlike `main` (which opens a clean single-tab window with `restore_tabs = false` and waits for the first folder reset before starting unlock), `strata-next` enables tab session persistence (`persist = true`) and races `unlock_argument::begin` against async `tabs_session::load_restorable`. If the target volume is already present when the window starts, the unlock/error modal opens first, causing `restore_session` to abort startup completely — leaving a blank window with an unstarted sidebar and risking overwriting the user's saved `tabs.toml`.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/shell.rs:367-370`:
    ```rust
    launch::Initial::Unlock(target) => {
        tabs::session::queue_present_start(self);
        crate::sidebar::unlock_argument::begin(self, target);
    }
    ```
  - `crates/strata-app/src/shell/tabs/session.rs:28-41`: `queue_present_start` sets `app.window.tabs.persist = true` and awaits `gio::spawn_blocking(tabs_session::load_restorable)`.
  - `crates/strata-app/src/sidebar/devices/unlock_argument.rs:181-205`: `begin` immediately runs `find(&target)` on the main-loop async task before the blocking-pool `load_restorable` completes, then queues `apply(app, found)` which opens a modal (`Passphrase required` or `"This is not an encrypted volume"` error dialog), making `shell::modal_open(app) == true`.
  - `crates/strata-app/src/shell/tabs/session.rs:65-68`: when `load_restorable` finishes, `restore_session` hits `if session.tabs.is_empty() || super::super::modal_open(app) { return; }` and returns early without opening any folder or calling `start_shown_tab`.

## Reproduction Steps

1. Configure `restore_tabs = true` in `settings.toml` and ensure `tabs.toml` contains a non-empty saved session (e.g., two saved tabs).
2. Ensure the target block device (either an already-plugged locked LUKS partition or a plain non-encrypted USB partition `/dev/sdX1`) is already visible to `gio::VolumeMonitor`.
3. Launch `strata --unlock-volume /dev/sdX1`.
4. `unlock_argument::begin` resolves `/dev/sdX1` on the main loop before `load_restorable` returns from the blocking thread, opening the passphrase or `"This is not an encrypted volume"` modal.
5. Dismiss or cancel the modal dialog.
6. Observe the window is left blank (no loaded folder, unstarted sidebar), and because `app.window.tabs.persist == true`, subsequent tab activity or window close can clobber `tabs.toml`.

## Expected vs Actual

- **Expected**: `strata --unlock-volume DEVICE` opens a clean single-tab window at the default folder with tab session restore and persistence disabled (`restore_tabs = false`, `persist = false`, leaving `tabs.toml` untouched), and starts `unlock_argument::begin` only after the initial folder finishes its first `BrowserEvent::Reset` (`main` `src/ui/window/launch.rs:73-98`, `src/ui/window/unlock_argument.rs:54-79`).
- **Actual**: `Initial::Unlock` enables `persist = true`, asynchronously attempts to restore saved tabs, races with `unlock_argument::begin`, aborts `restore_session` when the modal opens first (leaving a blank window), and can overwrite saved `tabs.toml`.

## Root Cause

- `crates/strata-app/src/shell.rs:367-370`: calls `tabs::session::queue_present_start(self)` instead of a clean non-persisted single-tab start, and starts `unlock_argument::begin` immediately instead of deferring until after the initial folder loads.
- `crates/strata-app/src/shell/tabs/session.rs:28-41,65-68`: `queue_present_start` sets `persist = true` and `restore_session` early-returns on `modal_open(app)` without falling back to `start_shown_tab` + `open_default_folder`.
- **`main` reference (`53fbf4034`)**: `src/ui/window/launch.rs:73-98` (`restore_tabs = false`) and `src/ui/window/unlock_argument.rs:54-79` (`after_first_folder` waiting for first `BrowserEvent::Reset`).

## Proposed Fix

1. Add a dedicated non-persisted clean-tab startup helper in `crates/strata-app/src/shell/tabs/session.rs` (e.g., `queue_clean_start(app)`): keep `app.window.tabs.persist = false`, do not load `tabs.toml`, call `start_shown_tab(app, tx)` and `open_default_folder(app, shown_tab(app), tx)`.
2. In `crates/strata-app/src/shell.rs:367-370` for `launch::Initial::Unlock(target)`, use `queue_clean_start(self)` and trigger `crate::sidebar::unlock_argument::begin(self, target)` only once the initial folder has started/emitted its first `BrowserEvent::Reset` (mirroring `main`'s `after_first_folder`).
3. Add a hosted test in `crates/strata-app/src/sidebar/devices/unlock_argument/tests.rs` launching `Initial::Unlock` with `restore_tabs = true`, an existing `tabs.toml`, and an immediately-resolved target (both encrypted and non-encrypted), asserting that the default folder opens, the sidebar starts, and `tabs.toml` is not modified.

## Resolution

- Added `tabs::session::queue_clean_start` in `crates/strata-app/src/shell/tabs/session.rs` to start a single non-persisted tab (`persist = false`) at the default folder without reading or modifying `tabs.toml`, and switched `launch::Initial::Unlock` in `crates/strata-app/src/shell.rs` to use it.
- Updated `sidebar::devices::unlock_argument::begin` to wait for the initial folder's first `BrowserEvent::Reset` before running the volume lookup, and to stop polling if the window closes early.
- Updated `tabs::session::restore_session` to return `bool` so `start_plain` falls back to starting the shown tab and opening the default folder (without stealing modal focus) if a modal is already open.
- Added hosted behavioral regression tests in `crates/strata-app/src/sidebar/devices/unlock_argument/tests.rs` and `crates/strata-app/src/shell/tabs/session/tests.rs`.

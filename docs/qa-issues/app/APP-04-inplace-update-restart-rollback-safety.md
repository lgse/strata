---
id: APP-04
title: "In-place update restart lacks 20s crash-rollback recovery, 60s cleanup, auto-restart, and safe waiter hygiene"
status: fixed
severity: P1
area: app
source_pass: pass1
category: "Parity Gap"
feature_nodes: [app/updates/install]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-04: In-place update restart lacks 20s crash-rollback recovery, 60s cleanup, auto-restart, and safe waiter hygiene

## Summary

The in-place update restart path in `strata-next` omits four critical safety mechanisms from `main`: 20-second crash-rollback recovery from `.strata-update-rollback`, 60-second startup cleanup of the rollback binary, automatic restart upon `UpdateInstall::Installed`, and safe off-UI-thread waiter spawning using `trusted_command` and `/proc/$pid/stat` PID-reuse verification. A broken update can leave users stranded with a crashing binary or accumulate stale rollback binaries indefinitely.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/mod.rs:1168-1202` (`spawn_relaunch_after_exit`) runs `Command::new("/bin/sh")` synchronously on the UI thread with `"while kill -0 \"$1\" 2>/dev/null; do sleep 0.1; done; exec \"$2\""` — no 20 s crash-rollback, no `/proc/$pid/stat` check, no 0.5 s settle delay, no `trusted_command`.
  - `crates/strata-app/src/settings_dialog/updates/mod.rs:433-436` sets `state.phase = UpdatePhase::Installed { returns_to_stable }` without triggering `restart_process`.
  - Searching `crates/` for `rollback_cleanup` / `.strata-update-rollback` cleanup finds zero startup hooks in `strata-app`.

## Reproduction Steps

1. Inspect `crates/strata-app/src/settings_dialog/mod.rs:1148-1202` and `crates/strata-app/src/settings_dialog/updates/mod.rs:433-436`.
2. Perform an in-place update where the newly installed binary exits non-zero within 20 s of launch (or close Settings while the update is downloading).
3. Observe:
   - Completing an install does not auto-restart Strata (silently stops in `UpdatePhase::Installed`).
   - Clicking Restart spawns a bare `exec "$2"` waiter with no rollback restoration if the new binary crashes immediately.
   - After a successful restart, `.strata-update-rollback` next to the binary is never cleaned up after 60 s.

## Expected vs Actual

- **Expected** (`main` `src/ui/settings/restart.rs:17-142`, `src/main.rs:390`, `src/ui/settings/updates.rs:609-624`):
  1. `UpdateInstall::Installed` automatically initiates restart (unless a close guard blocks closing).
  2. The relaunch waiter checks `/proc/$pid/stat` start time against PID reuse, settles 0.5 s after exit, launches the new binary via `strata_core::trusted_command` off the UI thread (`gio::spawn_blocking`), and if it crashes within 20 s restores `.strata-update-rollback` and relaunches it.
  3. Startup schedules `.strata-update-rollback` deletion 60 s after launch.
- **Actual**: None of those four safeguards are implemented in `strata-next`.

## Root Cause

- `crates/strata-app/src/settings_dialog/mod.rs:1168-1202` replaced `main`'s `restart.rs` with a minimal 10-line `/bin/sh` loop spawned directly on the UI thread.
- `crates/strata-app/src/settings_dialog/updates/mod.rs:433-436` transitions to `UpdatePhase::Installed` without calling `restart_process` / checking close guards.
- `crates/strata-app/src/launch.rs` does not call a `schedule_rollback_cleanup()` hook at startup.

## Proposed Fix

- Port `main`'s `src/ui/settings/restart.rs` into `crates/strata-app/src/settings_dialog/updates/restart.rs`:
  - Resolve the executable and spawn the waiter via `gio::spawn_blocking` and `strata_core::trusted_command`.
  - Verify `/proc/$pid/stat` start time, wait 0.5 s after exit, and restore + relaunch `.strata-update-rollback` if the updated binary exits abnormally within 20 s.
- Call `schedule_rollback_cleanup()` on startup in `crates/strata-app/src/launch.rs` (60 s timer).
- Trigger automatic restart in `apply_install_event` (`updates/mod.rs:433-436`) on `UpdateInstall::Installed` (respecting active close guards).
- Port `main`'s `src/ui/settings/tests/restart.rs` unit tests.

## Resolution

Ported all four in-place update restart safety mechanisms from `main` to `strata-next`:

- Added `crates/strata-app/src/settings_dialog/updates/restart.rs` and `shell::restart_application_async`: resolves the installed executable and spawns the relaunch waiter off the UI thread (`gio::spawn_blocking`) via `strata_core::trusted_command` and `strata_fs::child_environment::restore_command`, verifies `/proc/$pid/stat` start time against PID reuse, settles 0.5 s after exit, restores and execs `.strata-update-rollback` if the updated binary exits abnormally within 20 s, deduplicates concurrent restarts, and kills/reaps the waiter if a close guard activates or the requesting window closes before shutdown.
- Scheduled the 60-second off-UI-thread `.strata-update-rollback` cleanup (`schedule_rollback_cleanup`) during primary startup in `crates/strata-app/src/launch.rs` (unlinking only if the preserved regular file's device and inode are unchanged).
- Triggered automatic restart on `UpdateInstall::Installed` in both Settings (`crates/strata-app/src/settings_dialog/updates/mod.rs`, including background installs when Settings is closed) and the standalone Update Dialog (`crates/strata-app/src/settings_dialog/updates/dialog/mod.rs`), while respecting active close guards and keeping the `"Restart now"` button ready when blocked.
- Ported and extended behavioral tests in `crates/strata-app/src/settings_dialog/updates/restart/tests.rs`, `updates/tests.rs`, and `updates/dialog/tests.rs`.

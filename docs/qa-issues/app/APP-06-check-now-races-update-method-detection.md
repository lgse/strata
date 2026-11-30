---
id: APP-06
title: 'Clicking "Check now" before async UpdateMethod detection finishes runs an InPlace check'
status: fixed
severity: P2
area: app
source_pass: pass1
category: "Rune Bug"
feature_nodes: [app/updates, app/updates/package-managed]
verified_at: 8c235cb5c
rune_rev: 81d3d067
repro_status: verified-in-source
upstream_rune_issues: []
consolidated_ids: []
---

# APP-06: Clicking "Check now" before async UpdateMethod detection finishes runs an InPlace check

## Summary

Opening Settings → Updates starts async `UpdateMethod` detection (`detect_update_method`), during which `UpdatesState::effective_method()` falls back to `UpdateMethod::InPlace`. If a user on a package-managed install (Omarchy, pacman, or AUR) clicks **Check now** before detection finishes, Strata queries GitHub as an in-place install and offers an **Install update** button that should never appear on package-managed installs.

## Verification Status

- **Commit / Rune**: `strata-next` @ `8c235cb5c`, Rune @ `81d3d067`
- **Repro Status**: `verified-in-source`
- **Evidence**:
  - `crates/strata-app/src/settings_dialog/updates/mod.rs:141-143`: `pub(super) fn effective_method(&self) -> UpdateMethod { self.method.unwrap_or(UpdateMethod::InPlace) }`.
  - `crates/strata-app/src/settings_dialog/updates/mod.rs:450-467`: `start_check` immediately reads `state.effective_method()` without waiting for `state.method.is_some()` (unlike `maybe_run_due_check`, which defers behind `coordinator::resolve_update_method_async`).

## Reproduction Steps

1. On a package-managed install (e.g., Omarchy/pacman/AUR where `detect_update_method` performs filesystem/pacman checks asynchronously), open Settings → **Updates**.
2. Click **Check now** immediately before `detect_update_method` completes (`state.method == None`).
3. Observe `start_check` dispatching a check with `UpdateMethod::InPlace` instead of the package-managed method.

## Expected vs Actual

- **Expected** (`main` `src/ui/settings.rs:486-503`): Update checks never run with a guessed `UpdateMethod::InPlace`; **Check now** either waits until `resolve_update_method_async` resolves or is disabled while `state.method.is_none()`.
- **Actual**: `start_check` immediately runs with `effective_method() == UpdateMethod::InPlace` while `detecting_method == true`.

## Root Cause

- `crates/strata-app/src/settings_dialog/updates/mod.rs:141-143` defaults `None` to `UpdateMethod::InPlace`.
- `crates/strata-app/src/settings_dialog/updates/mod.rs:450-467` (`start_check`) does not gate on `state.method` being resolved, and `updates/view.rs` leaves **Check now** enabled while `detecting_method` is true.

## Proposed Fix

- Disable the **Check now** button in `crates/strata-app/src/settings_dialog/updates/view.rs` while `updates.method.is_none()`, and/or queue `start_check` behind `coordinator::resolve_update_method_async` in `updates/mod.rs:450-467` so no check can ever execute before the real `UpdateMethod` is known.
- Add a unit test in `crates/strata-app/src/settings_dialog/updates/tests.rs` clicking **Check now** while `method` is `None` and asserting that the resolved package-managed method is used.

## Resolution

- Deferred `start_check` behind `ensure_method_detected` / `coordinator::resolve_update_method_async` via `UpdatePhase::ResolvingMethod` whenever `UpdatesState::method` and `coordinator::cached_method()` are both `None`, eliminating the fallback to `UpdateMethod::InPlace` for **Check now**, automatic-update toggles, and channel changes.
- Rendered `UpdatePhase::ResolvingMethod` as checking with **Check now** disabled, ignored duplicate presses while waiting, and handled cancellation/superseding cleanly on Settings close, channel change, and coordinator updates.
- Added regression tests in `crates/strata-app/src/settings_dialog/updates/tests.rs` covering clicking **Check now** and toggling automatic updates before detection resolves (for `Omarchy` and `Pacman`), closing Settings mid-detection, and immediate checks once `method` is resolved.
